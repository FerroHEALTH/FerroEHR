// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared buffers the judged read of one COMPOSITION reads (#7556).
//!
//! The store holds EHRs of the CKM vital signs example, each composition
//! updated once, analyzed. The current read and the read by the id of the
//! current version of one composition, with and without the party store's
//! revisions, are explained three times each on one connection, and the last
//! count is held to [`CEILING`]: the head row and the version row by key, the
//! commit audit, the attestations and the revisions the read confirms. The
//! read of an earlier version also reads its own root node and the trunk
//! head's origins, and is held to
//! [`EARLIER_CEILING`]. No openEHR spec governs the cost of a read: our own
//! design.

use std::fmt::Write as _;

use serde_json::Value;
use sqlx::{PgConnection, PgPool};

use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::storage::version_repo::judged::{JUDGED_CURRENT, JUDGED_TREE};

use crate::fixtures::{ckm_example, uv};

/// The EHRs of the store.
const EHRS: usize = 10;

/// The compositions of each EHR.
const COMPOSITIONS: usize = 60;

/// The most shared buffers the judged read of the current version may read.
const CEILING: u64 = 15;

/// The most shared buffers the judged read of an earlier version may read.
const EARLIER_CEILING: u64 = 19;

/// The store, analyzed; returns one updated composition.
async fn seeded(svc: &FerroEhrService, pool: &PgPool) -> VoId {
    let body = ckm_example(svc, "vital-signs").await;
    let mut chosen = None;
    for _ in 0..EHRS {
        let ehr = crate::fixtures::create_ehr(svc).await;
        for _ in 0..COMPOSITIONS {
            let created = svc
                .create_composition(ehr, uv(&body, "249", None))
                .await
                .expect("commit a composition");
            let tip = created.version_uid();
            svc.update_composition(ehr, created.vo_id, uv(&body, "251", Some(&tip)))
                .await
                .expect("update the composition");
            chosen.get_or_insert(created.vo_id);
        }
    }
    crate::storage_plans::analyze_as_autovacuum(pool).await;
    chosen.expect("a seeded composition")
}

/// The snapshot a ride holds, as its door binds it.
async fn snapshot(conn: &mut PgConnection) -> String {
    sqlx::query_scalar("SELECT pg_current_snapshot()::text")
        .fetch_one(&mut *conn)
        .await
        .expect("a snapshot")
}

/// The shared buffers, the execution time and the plan of `sql` bound to `binds`.
async fn explained(
    conn: &mut PgConnection,
    sql: &str,
    vo_id: VoId,
    tree: Option<i32>,
    ride: bool,
) -> (u64, f64, Value) {
    let text = format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {sql}");
    let mut query = sqlx::query_scalar::<_, Value>(sqlx::AssertSqlSafe(text)).bind(vo_id);
    if let Some(trunk) = tree {
        query = query.bind(trunk).bind(0_i32).bind(0_i32);
    }
    if ride {
        query = query.bind(Some(snapshot(conn).await));
    }
    let plan = query.fetch_one(&mut *conn).await.expect("explain the read");
    let root = &plan[0]["Plan"];
    let buffers = ["Shared Hit Blocks", "Shared Read Blocks"]
        .iter()
        .filter_map(|key| root.get(*key).and_then(Value::as_u64))
        .sum();
    let time = plan[0]["Execution Time"].as_f64().unwrap_or_default();
    (buffers, time, plan)
}

/// The judged read of one composition reads its head and its version. One past its ceiling
/// prints its plan.
#[tokio::test]
async fn a_judged_composition_read_reads_its_head_and_its_version() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let vo_id = Box::pin(seeded(&svc, &pool)).await;
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let mut report = String::new();
    let mut over = String::new();
    for (name, sql, tree, ride, ceiling) in [
        ("current", JUDGED_CURRENT.plain, None, false, CEILING),
        ("current, riding", JUDGED_CURRENT.ride, None, true, CEILING),
        ("current by id", JUDGED_TREE.plain, Some(2), false, CEILING),
        (
            "current by id, riding",
            JUDGED_TREE.ride,
            Some(2),
            true,
            CEILING,
        ),
        (
            "earlier by id",
            JUDGED_TREE.plain,
            Some(1),
            false,
            EARLIER_CEILING,
        ),
        (
            "earlier by id, riding",
            JUDGED_TREE.ride,
            Some(1),
            true,
            EARLIER_CEILING,
        ),
    ] {
        let mut read = (0, 0.0, Value::Null);
        for _ in 0..3 {
            read = explained(&mut conn, sql, vo_id, tree, ride).await;
        }
        if read.0 > ceiling {
            writeln!(over, "{name}:\n{:#}", read.2).expect("a String takes the plan");
        }
        writeln!(
            report,
            "{name}: {} buffers (ceiling {ceiling}), {:.3} ms",
            read.0, read.1
        )
        .expect("a String takes the report");
    }
    eprintln!("{report}");
    assert!(
        over.is_empty(),
        "a judged read reads past its ceiling:\n{report}\n{over}"
    );
}
