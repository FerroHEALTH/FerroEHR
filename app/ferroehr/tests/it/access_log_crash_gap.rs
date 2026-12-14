// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A writer that answered before the flush and stopped with its server's
//! crash leaves a gap entry in the access log, never a silent loss (#7674).

use ferroehr::system_log::config::{AuditConfig, StoreConfig};
use ferroehr::system_log::sender::recovery::recover;
use ferroehr::system_log::sender::start;

/// The audit sender over `pool`, with no scheduled verification.
async fn sender(
    pool: sqlx::PgPool,
) -> (
    ferroehr::system_log::sender::AuditSender,
    ferroehr::system_log::sender::AuditHandle,
) {
    let config = AuditConfig {
        enabled: true,
        store: StoreConfig {
            verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            full_verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            max_verify_lag: ferrohealth_config::units::Duration::from_secs(0),
            ..StoreConfig::default()
        },
        ..AuditConfig::default()
    };
    start(config, None, pool).await.expect("the audit sender")
}

/// Inserts the row of a writer that stopped ten minutes ago, its answers
/// durable through `through`, under the boot token `token`.
async fn stopped_writer(pool: &sqlx::PgPool, token: uuid::Uuid, through: &str) -> uuid::Uuid {
    let run = uuid::Uuid::now_v7();
    sqlx::query(
        "INSERT INTO audit.access_log_durability (run_id, boot_token, durable_through, last_seen) \
         VALUES ($1, $2, $3::timestamptz, now() - interval '10 minutes')",
    )
    .bind(run)
    .bind(token)
    .bind(through)
    .execute(pool)
    .await
    .expect("the stopped writer's row");
    run
}

/// How many entries in the log name `text` in their content.
async fn naming(pool: &sqlx::PgPool, text: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_entry e WHERE e.content LIKE '%' || $1 || '%'",
    )
    .bind(text)
    .fetch_one(pool)
    .await
    .expect("the entries read")
}

/// A stopped writer under another boot token, a crash since, gets one gap
/// entry naming the interval from its durable mark; one under the current
/// token, no crash since, gets none; both rows leave (the running writer's
/// own row stays), and a pass that finds
/// nothing more writes nothing, so the boot-time pass and a later one write
/// the gap once between them.
#[tokio::test]
async fn a_crash_after_a_stopped_writer_leaves_a_gap_entry() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let token = ferroehr::access_log::intake::redo::boot_token(&mut conn)
        .await
        .expect("the boot token");
    drop(conn);
    stopped_writer(&pool, uuid::Uuid::now_v7(), "2026-12-14T10:00:00.250Z").await;
    stopped_writer(&pool, token, "2026-12-14T10:05:00Z").await;
    let (sender, handle) = sender(pool.clone()).await;
    let here = recover(&sender, &pool).await.expect("the recovery");
    assert!(here <= 1, "one gap at most: {here}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let gap = "2026-12-14T10:00:00.250000Z/";
    loop {
        let rows: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.access_log_durability \
              WHERE last_seen < now() - interval '1 minute'",
        )
        .fetch_one(&pool)
        .await
        .expect("the rows read");
        if rows == 0 && naming(&pool, gap).await == 1 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{rows} stopped writers' rows left, {} gap entries",
            naming(&pool, gap).await
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(recover(&sender, &pool).await.expect("a later pass"), 0);
    assert_eq!(naming(&pool, gap).await, 1, "the gap is written once");
    handle.shutdown(std::time::Duration::from_secs(5)).await;
}
