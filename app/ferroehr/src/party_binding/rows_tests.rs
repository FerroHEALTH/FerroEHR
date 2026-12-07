// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifier statements cost the same per row whatever the number of
//! rows a write holds (#7167). No openEHR spec governs the side table or
//! its SQL: our own design.

use std::time::{Duration, Instant};

use sqlx::Connection as _;
use uuid::Uuid;

use super::{IdentifierRow, Professional, write_identifiers};
use crate::db::acquire::acquire;
use crate::party_binding::linear_tests::{LARGE, SMALL, assert_linear, party_store, validity};

/// The runs each size is timed over; the fastest counts.
const RUNS: usize = 3;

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

/// The fastest of [`RUNS`] writes of `n` rows and as many professional
/// ranges, each row of a party of its own so the access fence of no party is
/// raised twice, each in a transaction rolled back.
async fn fastest(pool: &sqlx::PgPool, n: u32) -> Duration {
    let n = usize::try_from(n).expect("a size");
    let parties: Vec<Uuid> = (0..n).map(|_| Uuid::now_v7()).collect();
    let (rows, professional) = (rows(&parties, n), professional(&parties, n));
    let mut best = Duration::MAX;
    for _ in 0..RUNS {
        let mut conn = acquire(pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let started = Instant::now();
        write_identifiers(&mut tx, &parties, (&SELECTORS, None), &rows, &professional)
            .await
            .expect("the identifier rows are written");
        best = best.min(started.elapsed());
        tx.rollback().await.expect("rollback");
    }
    best
}

/// A write of [`LARGE`] identifier rows takes no more time per row than one
/// of [`SMALL`]: the rows are read off their arrays in one pass.
#[tokio::test]
async fn a_large_write_costs_no_more_per_row_than_a_small_one() {
    let (_db, pool) = party_store().await;
    let small = fastest(&pool, SMALL).await;
    assert_linear("an identifier write", small, fastest(&pool, LARGE).await);
}
