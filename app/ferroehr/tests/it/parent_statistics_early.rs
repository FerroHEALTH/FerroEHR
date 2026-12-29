// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A server that starts on an empty store collects its partitioned parents'
//! planner statistics within minutes of its first writes (#7687): the
//! maintenance task refreshes them at boot and again at each of its early
//! offsets before it falls back to the hourly refresh. No openEHR spec
//! governs planner statistics: our own design.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::Mutex;

use ferroehr::db::domain::DomainPools;
use ferroehr::db::parent_statistics::{
    EARLY_REFRESHES, GROWN_AT, Growth, REFRESH_INTERVAL, refreshing,
};
use ferroehr::service::FerroEhrService;

use crate::fixtures::{composition, uv};

/// The planner statistics `PostgreSQL` holds on the clinical parents, which
/// `inherited` marks as a parent's over all its partitions (`pg_stats`).
async fn parent_stats(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stats \
         WHERE schemaname = 'clinical' AND tablename IN ('node', 'version') AND inherited",
    )
    .fetch_one(pool)
    .await
    .expect("count the parents' statistics")
}

/// The maintenance task refreshes at boot, then 1, 5 and 15 minutes later,
/// then hourly.
#[test]
fn the_early_refreshes_come_before_the_hourly_one() {
    assert_eq!(
        EARLY_REFRESHES,
        [
            Duration::ZERO,
            Duration::from_mins(1),
            Duration::from_mins(5),
            Duration::from_mins(15),
        ]
    );
    assert_eq!(REFRESH_INTERVAL, Duration::from_hours(1));
}

/// `refreshing` runs at each early offset in turn, then at the interval after
/// the last of them.
#[tokio::test]
async fn refreshing_runs_at_each_offset_then_at_the_interval() {
    let start = tokio::time::Instant::now();
    let runs = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&runs);
    let early = [
        Duration::ZERO,
        Duration::from_millis(40),
        Duration::from_millis(120),
    ];
    let task = tokio::spawn(async move {
        refreshing(&early, Duration::from_millis(80), || {
            let recorded = Arc::clone(&recorded);
            async move { recorded.lock().await.push(start.elapsed()) }
        })
        .await;
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while runs.lock().await.len() < 5 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    task.abort();
    let runs = runs.lock().await.clone();
    let offsets = [0, 40, 120, 200, 280].map(Duration::from_millis);
    assert!(runs.len() >= 5, "five refreshes ran: {runs:?}");
    for (run, offset) in runs.iter().zip(offsets) {
        assert!(*run >= offset, "a refresh ran before its offset: {runs:?}");
    }
}

/// A refresh is due at each of the marks a growing store passes, and at no
/// version between them (#8471).
#[tokio::test]
async fn a_growing_store_is_refreshed_at_each_mark() {
    let growth = Growth::new();
    let mut committed = 0_u64;
    for mark in GROWN_AT {
        while committed < mark {
            assert!(
                futures::FutureExt::now_or_never(growth.grown()).is_none(),
                "no refresh is due at {committed} versions, before {mark}"
            );
            growth.count();
            committed += 1;
        }
        assert!(
            futures::FutureExt::now_or_never(growth.grown()).is_some(),
            "a refresh is due at {mark} versions"
        );
    }
}

/// The compositions after an import that registered more EHRs than the last mark are
/// refreshed at the marks all the same, by a count of their own (#8471).
#[tokio::test]
async fn compositions_after_an_import_of_ehrs_are_refreshed_at_each_mark() {
    let growth = Growth::new();
    let last = GROWN_AT.last().copied().unwrap_or_default();
    for _ in 0..=last {
        growth.count();
    }
    assert!(futures::FutureExt::now_or_never(growth.grown()).is_some());
    for mark in GROWN_AT {
        while growth.compositions() + 1 < mark {
            growth.count_composition();
        }
        assert!(
            futures::FutureExt::now_or_never(growth.grown()).is_none(),
            "no refresh is due before {mark} compositions"
        );
        growth.count_composition();
        assert!(
            futures::FutureExt::now_or_never(growth.grown()).is_some(),
            "a refresh is due at {mark} compositions"
        );
    }
}

/// A store that starts empty has no parent statistics after the boot
/// refresh, and has them after the next early refresh once it holds
/// compositions.
#[tokio::test]
async fn a_store_that_starts_empty_has_parent_statistics_after_the_next_early_refresh() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let (ran, mut runs) = tokio::sync::mpsc::unbounded_channel();
    let early = [Duration::ZERO, Duration::from_secs(2)];
    let refreshed = pools.clone();
    let task = tokio::spawn(async move {
        refreshing(&early, REFRESH_INTERVAL, || {
            let (pools, ran) = (refreshed.clone(), ran.clone());
            async move {
                let outcome = ferroehr::db::parent_statistics::refresh_pools(&pools).await;
                ran.send(outcome.map(|refreshed| refreshed.refused))
                    .expect("the test reads each refresh");
            }
        })
        .await;
    });

    let boot = runs.recv().await.expect("the boot refresh ran");
    assert_eq!(boot.expect("the boot refresh"), Vec::<String>::new());
    assert_eq!(
        parent_stats(&pool).await,
        0,
        "an empty store's parents hold no statistics"
    );

    let svc = FerroEhrService::new(&pools);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    for _ in 0..5 {
        svc.create_composition(ehr, uv(&composition("young store"), "249", None))
            .await
            .expect("commit a composition");
    }

    let next = runs.recv().await.expect("the next early refresh ran");
    task.abort();
    assert_eq!(next.expect("the next early refresh"), Vec::<String>::new());
    assert!(
        parent_stats(&pool).await > 0,
        "the next early refresh analyzed clinical.node and clinical.version"
    );
}
