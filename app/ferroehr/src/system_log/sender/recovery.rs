// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gap a server crash may have left in the access log, written into the
//! log itself (#7674).
//!
//! A writer that answers before the flush records how far its answers are
//! durable (`crate::access_log::intake::redo`). When it stopped without
//! removing its row and the server's boot token changed since, a crash or a
//! failover may have taken entries it answered after `durable_through`, and
//! no process is left to write them again. The log then holds an entry that
//! names that interval, sealed in its chain like any other, so no loss is
//! silent (Regulation (EU) 2025/327 Annex II 3.2, "every access event";
//! Regulation (EU) 2016/679 Art. 32(1)(c)). No specification governs the
//! mechanism: our own design.

use std::time::Duration;

use sqlx::PgPool;

use super::AuditSender;
use crate::access_log::intake::redo::{IDLE, boot_token};
use crate::db::acquire::acquire;
use crate::system_log::AuditError;
use crate::system_log::event::{
    ActingMode, AuditEvent, EntryScope, EventActionCode, EventOutcome, EventType, ObjectClass,
};

/// The operation the gap entry names.
pub const GAP_OPERATION: &str = "audit_access_log_gap";

/// An instant in UTC as ISO 8601 writes it, as `to_char` takes the pattern.
const UTC: &str = "YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"";

/// The accessor the gap entry names: the system itself.
const SYSTEM: &str = "ferroehr";

/// How often a running server looks for a stopped writer's row.
const EVERY: Duration = Duration::from_secs(300);

/// Starts [`run`] on the running runtime, the request runtime, whose
/// gathered writer the gap entry goes through.
pub(super) fn spawn(sender: &AuditSender) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run(sender.clone(), sender.inner.store.pool.clone()))
}

/// Looks for stopped writers now and every [`EVERY`] after, until the
/// handle aborts it.
#[expect(
    clippy::infinite_loop,
    reason = "the recovery runs until the audit handle aborts it on shutdown"
)]
async fn run(sender: AuditSender, pool: PgPool) {
    loop {
        if let Err(error) = recover(&sender, &pool).await {
            tracing::error!(%error, "the access log's crash recovery runs again");
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// Writes a gap entry for each stopped writer whose answers a crash may have
/// taken, and removes the row of every stopped writer; returns the gaps
/// written.
///
/// A writer is stopped when its row has not moved for three times its idle
/// mark. Its rows are taken `FOR UPDATE SKIP LOCKED`, so two replicas
/// starting together write each gap once; the removal commits after the gap
/// entry, flushed, so a crash between them writes the gap again, never not
/// at all.
///
/// # Errors
/// [`AuditError`] when a statement or the gap entry's write fails.
pub async fn recover(sender: &AuditSender, pool: &PgPool) -> Result<u64, AuditError> {
    let mut conn = acquire(pool).await?;
    let token = boot_token(&mut conn).await?;
    let mut tx = sqlx::Connection::begin(&mut *conn).await?;
    let stopped: Vec<(uuid::Uuid, uuid::Uuid, String, String)> = sqlx::query_as(
        "SELECT d.run_id, d.boot_token, pg_catalog.to_char(d.durable_through AT TIME ZONE 'UTC', $2), \
                pg_catalog.to_char((SELECT b.created FROM audit.access_log_boot b) AT TIME ZONE 'UTC', $2) \
           FROM audit.access_log_durability d \
          WHERE d.last_seen < pg_catalog.now() - $1::interval \
          FOR UPDATE OF d SKIP LOCKED",
    )
    .bind(format!("{} seconds", IDLE.as_secs().saturating_mul(3)))
    .bind(UTC)
    .fetch_all(&mut *tx)
    .await?;
    let mut gaps = 0;
    for (_, seen, durable_through, crashed) in &stopped {
        if *seen != token {
            sender
                .record(vec![gap_event(durable_through, crashed)], None)
                .await?;
            gaps += 1;
        }
    }
    if !stopped.is_empty() {
        let runs: Vec<uuid::Uuid> = stopped.iter().map(|(run, ..)| *run).collect();
        sqlx::query("SET LOCAL synchronous_commit = on")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM audit.access_log_durability WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if gaps > 0 {
        tracing::error!(
            gaps,
            "a database crash may have taken access-log entries; the log records the interval"
        );
    }
    Ok(gaps)
}

/// The record of the interval from `from` to `to` in which the access log
/// may miss entries: a change to what the log means, by the system, naming
/// the interval as ISO 8601 writes it.
#[must_use]
pub fn gap_event(from: &str, to: &str) -> AuditEvent {
    let mut event = AuditEvent::new(
        EventActionCode::Create,
        ObjectClass::ApplicationActivity,
        EventOutcome::SeriousFailure,
    );
    event.event_type = Some(EventType::rest(GAP_OPERATION));
    event.object_id = Some(format!("{from}/{to}"));
    event.entry = EntryScope::LogMeaning;
    SYSTEM.clone_into(&mut event.user_id);
    event.actor.mode = Some(ActingMode::System);
    event
}
