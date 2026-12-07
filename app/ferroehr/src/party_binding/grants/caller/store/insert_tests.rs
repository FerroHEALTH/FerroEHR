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

/// The runs each size is timed over; the fastest counts.
const RUNS: usize = 3;

/// `n` memberships, each of a team of its own from a date of its own.
fn memberships(n: usize) -> Vec<CallerFact> {
    (0..n)
        .map(|i| CallerFact {
            ordinal: i32::try_from(i).expect("an ordinal"),
            kind: FactKind::MemberOf,
            value: FactValue::Team(Uuid::now_v7()),
            validity: Some(serde_json::json!({
                "_type": "DV_INTERVAL",
                "lower": {"_type": "DV_DATE", "value": format!("2026-{:02}-01", i % 12 + 1)},
                "lower_unbounded": false,
                "upper_unbounded": true,
            })),
            not_before: Bound::Open,
            not_after: Bound::Open,
            about: None,
        })
        .collect()
}

/// The fastest of [`RUNS`] inserts of `n` memberships of one holder, each
/// about a party of its own so the access fence of no party is raised twice,
/// each in a transaction rolled back.
async fn fastest(pool: &sqlx::PgPool, n: usize) -> Duration {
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

/// An insert of 32768 caller facts takes no more time per fact than one
/// of 2048: the facts are read off their arrays in one pass.
#[tokio::test]
async fn a_large_insert_costs_no_more_per_fact_than_a_small_one() {
    let db = testkit::db().await.expect("testkit database");
    let pool = crate::db::domain_pool_from(&db.pool(), crate::db::domain::Domain::Party);
    let small = fastest(&pool, 2048).await;
    let large = fastest(&pool, 32768).await;
    let per_small = small.as_secs_f64() / 2048.0;
    let per_large = large.as_secs_f64() / 32768.0;
    assert!(
        per_large <= 1.5 * per_small,
        "per fact: {per_large:.6} s at 32768 facts against {per_small:.6} s at 2048 \
         ({large:?} and {small:?} an insert)"
    );
}
