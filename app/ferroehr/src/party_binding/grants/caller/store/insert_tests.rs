// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The caller facts insert costs the same per fact whatever the number of
//! facts a head holds (#7167). No openEHR spec governs the side table or its
//! SQL: our own design.

use std::time::{Duration, Instant};

use sqlx::Connection as _;
use uuid::Uuid;

use super::insert;
use crate::db::acquire::acquire;
use crate::party_binding::grants::caller::{CallerFact, FactKind, FactValue};
use crate::party_binding::grants::derive::Bound;
use crate::party_binding::grants::store::GrantHead;
use crate::party_binding::linear_tests::{LARGE, SMALL, assert_linear, party_store, validity};

/// The runs each size is timed over; the fastest counts.
const RUNS: usize = 3;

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

/// The fastest of [`RUNS`] inserts of `n` memberships of one holder, each
/// about a party of its own so the access fence of no party is raised twice,
/// each in a transaction rolled back.
async fn fastest(pool: &sqlx::PgPool, n: u32) -> Duration {
    let n = usize::try_from(n).expect("a size");
    let holder = Uuid::now_v7();
    let facts = memberships(n);
    let facts: Vec<&CallerFact> = facts.iter().collect();
    let about: Vec<Uuid> = (0..n).map(|_| Uuid::now_v7()).collect();
    let mut best = Duration::MAX;
    for _ in 0..RUNS {
        let head = GrantHead {
            vo_id: holder,
            lifecycle_state: "532",
            facts: None,
        };
        let mut conn = acquire(pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let started = Instant::now();
        let came = insert(head, about.clone(), None, &facts)
            .run(&mut tx)
            .await
            .expect("the facts are inserted");
        best = best.min(started.elapsed());
        assert_eq!(came.len(), n, "every fact is inserted");
        tx.rollback().await.expect("rollback");
    }
    best
}

/// An insert of [`LARGE`] caller facts takes no more time per fact than one
/// of [`SMALL`]: the facts are read off their arrays in one pass.
#[tokio::test]
async fn a_large_insert_costs_no_more_per_fact_than_a_small_one() {
    let (_db, pool) = party_store().await;
    let small = fastest(&pool, SMALL).await;
    assert_linear("a caller facts insert", small, fastest(&pool, LARGE).await);
}
