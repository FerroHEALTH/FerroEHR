// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An idle audit subsystem commits only when it has work (#7307, #7478):
//! once the frontier has marked and passed the logs and merged the search
//! index's pending list, the chainer
//! rests and its round runs every 30 s until a write wakes it, and the
//! reservation reconciler looks once at start and then every 30 s while no
//! write of the replica held records. No specification governs the cadence:
//! our own design.

use std::time::Duration;

use ferroehr::access_log::store::AccessLogStore;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::sender;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use sqlx::{PgConnection, PgPool};

/// The window the test counts the idle statements over.
const WINDOW: Duration = Duration::from_secs(10);

/// The top-level statements a resting audit subsystem may run in [`WINDOW`]:
/// none, since its next frontier round and its next reservation look are
/// 30 s away. The frontier round once a second ran ten (#7307), and the
/// reconciler every 10 s three more.
const IDLE_IN_WINDOW: i64 = 0;

/// How long a write may wait for the chainer it wakes to pass it.
const WOKEN_WITHIN: Duration = Duration::from_secs(2);

/// The top-level statements the test's database ran since the last reset,
/// leaving out the test's own reads of the statement table.
async fn statements(conn: &mut PgConnection) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%pg_stat_statements%'",
    )
    .fetch_one(conn)
    .await
    .expect("pg_stat_statements reads")
}

/// The merges of the access log's search pending list the test's database
/// ran since the last reset: one for each frontier round that passed new
/// entries (#7552).
async fn merges(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND query = 'SELECT audit.access_log_clean_pending()'",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// Waits until a frontier round passed new entries after `before` merges,
/// at most `within`; whether one did.
async fn passed_within(pool: &PgPool, before: i64, within: Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    while std::time::Instant::now() < deadline {
        if merges(pool).await > before {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    merges(pool).await > before
}

/// A read of a composition, as a request records it.
fn read() -> AuditEvent {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Composition,
        EventOutcome::Success,
    );
    "alice".clone_into(&mut event.user_id);
    event.object_id = Some("8fa1::ferroehr::1".to_owned());
    event.event_type = Some(EventType::rest("composition_get"));
    event
}

/// Once the logs it holds are marked and passed, an idle audit subsystem with
/// its reconciler runs [`IDLE_IN_WINDOW`] statements in [`WINDOW`], and a
/// write wakes the resting chainer, which passes it within [`WOKEN_WITHIN`]
/// (#7478).
#[tokio::test]
async fn an_idle_audit_subsystem_commits_only_when_it_has_work() {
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
        .expect("an entry the frontier marks and passes");
    let config = AuditConfig {
        enabled: true,
        ..AuditConfig::default()
    };
    let (sender, mut handle) = sender::start(config, None, pool.clone())
        .await
        .expect("the audit sender");
    let before = merges(&pool).await;
    handle.reconcile_reservations(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    assert!(
        passed_within(&pool, before, Duration::from_secs(30)).await,
        "the chainer passes the entry"
    );
    // NOTE: our own design (#7307), the round after the pass finds nothing and rests.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    // NOTE: our own design (#7506), the count's reads share one connection opened before the
    // window, since a connection the pool opens inside it counts its session setup.
    let mut counter = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("the counting connection");
    let evicted = testkit::statements::statement_window(&mut *counter)
        .await
        .expect("the statement counts reset");
    tokio::time::sleep(WINDOW).await;
    let ran = statements(&mut counter).await;
    testkit::statements::assert_statements_kept(&mut *counter, evicted)
        .await
        .expect("no statement was evicted from the count");
    drop(counter);
    eprintln!("a resting audit subsystem ran {ran} statements in {WINDOW:?}");
    assert!(
        ran <= IDLE_IN_WINDOW,
        "a resting audit subsystem ran {ran} statements in {WINDOW:?}, over {IDLE_IN_WINDOW}"
    );

    let merged = merges(&pool).await;
    let before: i64 = sqlx::query_scalar("SELECT max(id) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the log reads");
    sender
        .record(vec![read()], None)
        .await
        .expect("the read is recorded");
    let after: i64 = sqlx::query_scalar("SELECT max(id) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the log reads");
    assert!(after > before, "the read wrote an access-log entry");
    let woken = passed_within(&pool, merged, WOKEN_WITHIN).await;
    handle.shutdown(Duration::from_secs(5)).await;
    assert!(
        woken,
        "the write wakes the resting chainer, which passes it"
    );
}
