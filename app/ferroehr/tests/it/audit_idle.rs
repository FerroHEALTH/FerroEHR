// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An idle audit subsystem commits only at its lanes' cadence (#7307): once
//! the frontier has marked, passed and indexed the logs, the chainer rests
//! and its round runs once a second, so the perf gate's idle phase stays
//! under its limit of 5 transactions a second. No specification governs the
//! cadence: our own design.

use std::time::Duration;

use ferroehr::access_log::store::AccessLogStore;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::sender;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;

/// The window the test counts the idle statements over.
const WINDOW: Duration = Duration::from_secs(5);

/// The top-level statements a second an idle audit subsystem may run: the
/// resting frontier round once a second, with room for one more. Each runs
/// as a transaction of its own, so this bounds the commits too, well under
/// the gate's limit of 5 (`scripts/perf/plan.toml`).
const IDLE_PER_SECOND: u64 = 2;

/// The top-level statements the test's database ran since the last reset,
/// leaving out the test's own reads of the statement table.
async fn statements(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%pg_stat_statements%'",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// Once the logs it holds are marked, passed and indexed, an idle audit
/// subsystem runs at most [`IDLE_PER_SECOND`] statements a second; the
/// frontier round every 100 ms ran twenty (#7307).
#[tokio::test]
async fn an_idle_audit_subsystem_commits_only_at_the_resting_cadence() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    let entry: AccessLogEntry = serde_json::from_value(crate::access_log_store::example())
        .expect("the example entry reads");
    AccessLogStore::new(pool.clone())
        .append(vec![entry])
        .await
        .expect("an entry the frontier marks and the index copies");
    let config = AuditConfig {
        enabled: true,
        ..AuditConfig::default()
    };
    let (_sender, handle) = sender::start(config, None, pool.clone())
        .await
        .expect("the audit sender");
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let indexed: bool = sqlx::query_scalar(
            "SELECT s.last_id >= (SELECT max(id) FROM audit.access_log_entry) \
               FROM audit.access_log_index_state s WHERE s.singleton",
        )
        .fetch_one(&pool)
        .await
        .expect("the index cursor reads");
        if indexed {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the chainer indexes the entry"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // NOTE: our own design (#7307), the round after the index pass finds nothing and rests.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the statement counts reset");
    tokio::time::sleep(WINDOW).await;
    let ran = statements(&pool).await;
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
    handle.shutdown(Duration::from_secs(5)).await;
    let limit = IDLE_PER_SECOND * WINDOW.as_secs();
    assert!(
        u64::try_from(ran).unwrap_or(u64::MAX) <= limit,
        "an idle audit subsystem ran {ran} statements in {WINDOW:?}, over {limit}"
    );
}
