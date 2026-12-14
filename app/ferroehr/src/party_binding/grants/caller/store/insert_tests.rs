// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The caller facts insert costs the same per fact whatever the number of
//! facts a head holds (#7167). No openEHR spec governs the side table or its
//! SQL: our own design.

use std::time::Duration;

use sqlx::Connection as _;
use uuid::Uuid;

use super::insert;
use crate::db::acquire::acquire;
use crate::party_binding::grants::caller::{CallerFact, FactKind, FactValue};
use crate::party_binding::grants::derive::Bound;
use crate::party_binding::grants::store::GrantHead;
use crate::party_binding::linear_tests::{
    Cpu, LARGE, SMALL, assert_linear, backend, fastest, party_store, validity,
};

/// `n` memberships, each of a team of its own from a date of its own.
fn memberships(n: usize) -> Vec<CallerFact> {
    (0..n)
        .map(|i| CallerFact {
            ordinal: i32::try_from(i).expect("an ordinal"),
            kind: FactKind::MemberOf,
            value: FactValue::Team(Uuid::now_v7()),
            validity: Some(validity(u32::try_from(i).expect("a fact"))),
            not_before: Bound::Open,
            not_after: Bound::Open,
            about: None,
        })
        .collect()
}

/// The holder of an insert of `n` memberships, its facts, and the party
/// each is about, each a party of its own so the access fence of no party is
/// raised twice.
struct Insert {
    holder: Uuid,
    facts: Vec<CallerFact>,
    about: Vec<Uuid>,
}

impl Insert {
    /// An insert of `n` memberships.
    fn of(n: u32) -> Self {
        let n = usize::try_from(n).expect("a size");
        Self {
            holder: Uuid::now_v7(),
            facts: memberships(n),
            about: (0..n).map(|_| Uuid::now_v7()).collect(),
        }
    }

    /// The time the insert takes on `pool`, in a transaction rolled back.
    async fn timed(&self, (pool, cpu): (&sqlx::PgPool, &Cpu)) -> Duration {
        let facts: Vec<&CallerFact> = self.facts.iter().collect();
        let head = GrantHead {
            vo_id: self.holder,
            lifecycle_state: "532",
            facts: None,
        };
        let mut conn = acquire(pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let pid = backend(&mut tx).await;
        let started = cpu.of(pid).await;
        let came = insert(head, self.about.clone(), None, &facts)
            .run(&mut tx)
            .await
            .expect("the facts are inserted");
        let took = cpu.of(pid).await.saturating_sub(started);
        assert_eq!(came.len(), facts.len(), "every fact is inserted");
        tx.rollback().await.expect("rollback");
        took
    }
}

/// An insert of [`LARGE`] caller facts takes no more time per fact than one
/// of [`SMALL`]: the facts are read off their arrays in one pass.
#[tokio::test]
async fn a_large_insert_costs_no_more_per_fact_than_a_small_one() {
    let (_db, pool, cpu) = party_store().await;
    let (small, large) = (Insert::of(SMALL), Insert::of(LARGE));
    let (small, large) = fastest(async |n| {
        let insert = if n == SMALL { &small } else { &large };
        insert.timed((&pool, &cpu)).await
    })
    .await;
    assert_linear("a caller facts insert", small, large);
}
