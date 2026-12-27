// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The planner statistics after a bulk write (#7488): autovacuum analyzes a
//! table only when its launcher next visits the database, so a refresh after
//! a bulk load analyzes every table whose changed rows passed autovacuum's
//! analyze point, and a query on the freshly committed rows plans on their
//! statistics (PostgreSQL 18, §14.4.9 Run ANALYZE Afterwards, §24.1.6 The
//! Autovacuum Daemon). No openEHR spec governs planner statistics: our own
//! design.

use ferroehr::service::FerroEhrService;
use serde_json::Value;
use sqlx::PgPool;

use crate::fixtures::{ckm_example, create_ehr, uv};

/// The EHRs the bulk write commits, one composition each: past the 50 rows
/// at which autovacuum would analyze an empty table.
const EHRS: usize = 60;

/// The tables a stored query over compositions reads, which the bulk write
/// grows.
const GROWN: [&str; 3] = ["contribution", "version_hot", "vo_head"];

/// Takes the test's tables out of autovacuum, so only the refresh analyzes
/// them.
pub(crate) async fn without_autovacuum(pool: &PgPool) {
    sqlx::query(
        "DO $$ DECLARE t regclass; BEGIN \
         FOR t IN SELECT c.oid::regclass FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.relkind = 'r' AND n.nspname IN ('clinical', 'party') LOOP \
           EXECUTE format('ALTER TABLE %s SET (autovacuum_enabled = off)', t); \
         END LOOP; END $$",
    )
    .execute(pool)
    .await
    .expect("the test's tables leave autovacuum");
}

/// The rows changed since `table` was last analyzed, and whether it ever was.
async fn analyzed(pool: &PgPool, table: &str) -> (i64, bool) {
    sqlx::query_as(
        "SELECT n_mod_since_analyze, last_analyze IS NOT NULL OR last_autoanalyze IS NOT NULL \
         FROM pg_stat_all_tables WHERE schemaname = 'clinical' AND relname = $1",
    )
    .bind(table)
    .fetch_one(pool)
    .await
    .expect("the table's statistics state reads")
}

/// The rows the planner expects `clinical.contribution` to hold.
async fn planned_rows(pool: &PgPool) -> i64 {
    let plan: Value =
        sqlx::query_scalar("EXPLAIN (FORMAT JSON) SELECT * FROM clinical.contribution")
            .fetch_one(pool)
            .await
            .expect("the plan reads");
    plan[0]["Plan"]["Plan Rows"]
        .as_i64()
        .expect("the plan's rows")
}

/// Commits [`EHRS`] EHRs with one composition each.
async fn bulk_write(svc: &FerroEhrService, example: &Value) {
    for _ in 0..EHRS {
        let ehr = create_ehr(svc).await;
        svc.create_composition(ehr, uv(example, "249", None))
            .await
            .expect("commit a lab result");
    }
}

/// A refresh after a bulk load analyzes every table the load wrote at once,
/// so the planner expects the rows a table holds (#7488).
#[tokio::test]
async fn a_refresh_after_a_bulk_load_plans_on_its_statistics() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    without_autovacuum(&pool).await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    let example = ckm_example(&svc, "generic-lab-test-result").await;
    bulk_write(&svc, &example).await;

    let refreshed = ferroehr::db::parent_statistics::refresh_loaded(&pools)
        .await
        .expect("refresh both stores");
    assert!(refreshed.refused.is_empty(), "{refreshed:?}");
    for table in GROWN {
        assert!(
            refreshed
                .analyzed
                .iter()
                .any(|t| *t == format!("clinical.{table}")),
            "clinical.{table} is analyzed: {refreshed:?}"
        );
    }
    let held: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.contribution")
        .fetch_one(&pool)
        .await
        .expect("the contributions count");
    assert_eq!(
        planned_rows(&pool).await,
        held,
        "the planner expects the rows the table holds"
    );
}

/// The scheduled refresh analyzes a table whose changed rows passed
/// autovacuum's analyze point, and leaves it alone once no write moved it
/// (#7488).
#[tokio::test]
async fn the_scheduled_refresh_analyzes_a_table_left_behind() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    without_autovacuum(&pool).await;
    // NOTE: PostgreSQL 18, §27.2, a backend reports its changed rows at the latest when it exits.
    let writer = PgPool::connect(db.url()).await.expect("the writer's pool");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&writer));
    let example = ckm_example(&svc, "generic-lab-test-result").await;
    bulk_write(&svc, &example).await;
    drop(svc);
    writer.close().await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    for table in GROWN {
        while analyzed(&pool, table).await.0 <= 50 {
            assert!(
                std::time::Instant::now() < deadline,
                "{table}: the changed rows reach the statistics"
            );
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let refreshed = ferroehr::db::parent_statistics::refresh_pools(&pools)
        .await
        .expect("refresh both stores");
    assert!(refreshed.refused.is_empty(), "{refreshed:?}");
    for table in GROWN {
        assert!(
            refreshed
                .analyzed
                .iter()
                .any(|t| *t == format!("clinical.{table}")),
            "clinical.{table} is analyzed: {refreshed:?}"
        );
        assert_eq!(
            analyzed(&pool, table).await,
            (0, true),
            "clinical.{table} carries the statistics of the bulk write"
        );
    }
    let again = ferroehr::db::parent_statistics::refresh_pools(&pools)
        .await
        .expect("refresh both stores again");
    assert!(
        GROWN
            .iter()
            .all(|table| !again.analyzed.contains(&format!("clinical.{table}"))),
        "a table no write moved since is left alone: {again:?}"
    );
}
