// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifier statements cost the same per row whatever the number of
//! rows a write holds (#7167). No openEHR spec governs the side table or
//! its SQL: our own design.

use std::time::Duration;

use sqlx::Connection as _;
use uuid::Uuid;

use super::{IdentifierRow, Professional, write_identifiers};
use crate::db::acquire::acquire;
use crate::party_binding::linear_tests::{
    Cpu, LARGE, SMALL, assert_linear, backend, fastest, party_store, validity,
};

/// The selectors the rows hold.
const SELECTORS: [&str; 1] = ["key"];

/// `n` key rows, each of a party of its own in `parties` and with a value of
/// its own.
fn rows(parties: &[Uuid], n: usize) -> Vec<IdentifierRow> {
    (0..n)
        .map(|i| IdentifierRow {
            party: parties[i % parties.len()],
            selector: "key",
            issuer: "https://idp.example".to_owned(),
            identifier_type: "sub".to_owned(),
            value: format!("login-{i:06}"),
            lifecycle_state: "532".to_owned(),
        })
        .collect()
}

/// `n` professional date ranges, one for each of `parties`.
fn professional(parties: &[Uuid], n: usize) -> Vec<Professional> {
    (0..n)
        .map(|i| Professional {
            party: parties[i % parties.len()],
            validity: Some(validity(u32::try_from(i).expect("a row"))),
        })
        .collect()
}

/// The parties of a write of `n` rows, its key rows and its professional
/// date ranges, each row of a party of its own so the access fence of no
/// party is raised twice.
struct Write {
    parties: Vec<Uuid>,
    rows: Vec<IdentifierRow>,
    professional: Vec<Professional>,
}

impl Write {
    /// A write of `n` rows.
    fn of(n: u32) -> Self {
        let n = usize::try_from(n).expect("a size");
        let parties: Vec<Uuid> = (0..n).map(|_| Uuid::now_v7()).collect();
        let (rows, professional) = (rows(&parties, n), professional(&parties, n));
        Self {
            parties,
            rows,
            professional,
        }
    }

    /// The time the write takes on `pool`, in a transaction rolled back.
    async fn timed(&self, (pool, cpu): (&sqlx::PgPool, &Cpu)) -> Duration {
        let mut conn = acquire(pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let pid = backend(&mut tx).await;
        let started = cpu.of(pid).await;
        write_identifiers(
            &mut tx,
            &self.parties,
            (&SELECTORS, None),
            &self.rows,
            &self.professional,
        )
        .await
        .expect("the identifier rows are written");
        let took = cpu.of(pid).await.saturating_sub(started);
        tx.rollback().await.expect("rollback");
        took
    }
}

/// A write of [`LARGE`] identifier rows takes no more time per row than one
/// of [`SMALL`]: the rows are read off their arrays in one pass.
#[tokio::test]
async fn a_large_write_costs_no_more_per_row_than_a_small_one() {
    let (_db, pool, cpu) = party_store().await;
    let (small, large) = (Write::of(SMALL), Write::of(LARGE));
    let (small, large) = fastest(async |n| {
        let write = if n == SMALL { &small } else { &large };
        write.timed((&pool, &cpu)).await
    })
    .await;
    assert_linear("an identifier write", small, large);
}
