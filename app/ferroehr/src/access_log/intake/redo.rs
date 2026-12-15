// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entries the gathered writer answered before their flush, kept until
//! the read lane has flushed them and written again after a crash (#7674).
//!
//! Under `[audit.store] read_durability = "after_answer"` an entry answers once
//! its statement committed asynchronously (`PostgreSQL` docs §28.4
//! Asynchronous Commit). The writer then flushes the write-ahead log through
//! every commit answered before ([`flush`]), so the read lane flushes once
//! per write as under `before_answer` and a clinical write's commit shares
//! those flushes, and forgets the entries the flush covers. A failed flush
//! leaves them to the watch. A crash of the server before the flush empties
//! the unlogged boot token (`audit.access_log_boot`), and the watch that sees
//! a new token writes every entry it keeps that the log no longer holds
//! again, flushed.
//! The watch records how far its answers are durable in
//! `audit.access_log_durability`, so a crash that stops the writer too is
//! found at the next start and written into the log as a gap
//! (`crate::system_log::sender::recovery`). No specification governs it:
//! our own design.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use sqlx::PgConnection;
use tokio::sync::{Notify, mpsc, oneshot};

use super::IntakeEntry;
use super::gather::{Known, write_known};
use crate::access_log::store::AccessLogError;
use crate::db::acquire::{Checkout, acquire};
use crate::system_log::config::ReadDurability;

/// Flushes the write-ahead log through a record of its own and reads the
/// server's boot token.
// NOTE: PostgreSQL docs "Replication Management Functions", a non-transactional message with
// flush true is flushed before the call returns, and with it every record before it.
const FLUSH: &str = "SELECT pg_catalog.pg_logical_emit_message(false, 'ferroehr.access_log', \
     ''::text, true)::text, (SELECT b.token FROM audit.access_log_boot b)";

/// Reads the server's boot token, flushing nothing.
const TOKEN: &str = "SELECT NULL::text, (SELECT b.token FROM audit.access_log_boot b)";

/// The most entries a writer keeps unflushed; a batch past it is written
/// flushed before it answers, so no answered entry is ever dropped unkept.
pub(super) const REDO_MAX: usize = 65_536;

/// How long the watch waits to flush again after a round that failed while
/// it keeps entries.
const ACTIVE: Duration = Duration::from_millis(200);

/// How often the watch marks its row while it keeps none, so a starting
/// replica can tell a running writer from a stopped one.
pub const IDLE: Duration = Duration::from_secs(30);

/// How often the watch marks its row while it keeps entries.
const MARK: Duration = Duration::from_secs(5);

/// The entries answered before their flush, in the order they answered.
#[derive(Debug, Default)]
pub(super) struct Exposure {
    held: Mutex<Held>,
    wake: Notify,
}

/// The batches an [`Exposure`] keeps, each under the number it answered as.
#[derive(Debug, Default)]
struct Held {
    next: u64,
    batches: VecDeque<(u64, Vec<IntakeEntry>)>,
    entries: usize,
    /// The server's boot token as the watch last saw it.
    boot: Option<uuid::Uuid>,
}

impl Exposure {
    /// The kept batches, recovered from a poisoned lock, which leaves them
    /// whole: each change is one push or pop.
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `count` more entries may answer before their flush.
    pub(super) fn room(&self, count: usize) -> bool {
        self.held().entries.saturating_add(count) <= REDO_MAX
    }

    /// Keeps `entries`, which answered before their flush.
    pub(super) fn expose(&self, entries: Vec<IntakeEntry>) {
        if entries.is_empty() {
            return;
        }
        let mut held = self.held();
        held.next = held.next.saturating_add(1);
        let number = held.next;
        held.entries = held.entries.saturating_add(entries.len());
        held.batches.push_back((number, entries));
    }

    /// Records `token` as the server's boot token the watch saw.
    fn seen(&self, token: uuid::Uuid) {
        self.held().boot = Some(token);
    }

    /// Whether `token` is the boot token the watch last saw.
    fn same_server(&self, token: uuid::Uuid) -> bool {
        self.held().boot == Some(token)
    }

    /// The number of the newest kept batch, `None` when none is kept.
    fn newest(&self) -> Option<u64> {
        self.held().batches.back().map(|(number, _)| *number)
    }

    /// Forgets the batches up to `through`, which the read lane flushed.
    fn confirm(&self, through: u64) {
        let mut held = self.held();
        while held
            .batches
            .front()
            .is_some_and(|(number, _)| *number <= through)
        {
            if let Some((_, entries)) = held.batches.pop_front() {
                held.entries = held.entries.saturating_sub(entries.len());
            }
        }
    }

    /// Every kept entry, no longer kept.
    fn take(&self) -> Vec<IntakeEntry> {
        let mut held = self.held();
        held.entries = 0;
        held.batches
            .drain(..)
            .flat_map(|(_, entries)| entries)
            .collect()
    }

    /// Keeps `entries` again, before every other, after a redo that failed.
    fn restore(&self, entries: Vec<IntakeEntry>) {
        if entries.is_empty() {
            return;
        }
        let mut held = self.held();
        held.entries = held.entries.saturating_add(entries.len());
        held.batches.push_front((0, entries));
    }
}

/// Flushes the write-ahead log through every entry kept so far on a
/// connection of `pool`, and forgets them when the server is the one the
/// watch last saw; otherwise, or when the flush fails, wakes the watch to
/// settle them.
pub(super) async fn flush(pool: &sqlx::PgPool, exposure: &Exposure) {
    let Some(through) = exposure.newest() else {
        return;
    };
    let flushed: Result<(Option<String>, Option<uuid::Uuid>), AccessLogError> = async {
        let mut conn = acquire(pool).await?;
        Ok(sqlx::query_as(FLUSH).fetch_one(&mut *conn).await?)
    }
    .await;
    match flushed {
        Ok((_, Some(token))) if exposure.same_server(token) => exposure.confirm(through),
        Ok(_) => exposure.wake.notify_one(),
        Err(error) => {
            tracing::warn!(%error, "the flush of answered access-log entries failed; the watch settles them");
            exposure.wake.notify_one();
        }
    }
}

/// The server's boot token: the one in `audit.access_log_boot`, or a new one
/// when crash recovery emptied it.
///
/// # Errors
/// The store errors when a statement fails.
pub async fn boot_token(conn: &mut PgConnection) -> Result<uuid::Uuid, AccessLogError> {
    sqlx::query(
        "INSERT INTO audit.access_log_boot (token) VALUES ($1) ON CONFLICT (singleton) DO NOTHING",
    )
    .bind(uuid::Uuid::now_v7())
    .execute(&mut *conn)
    .await?;
    let token = sqlx::query_scalar("SELECT b.token FROM audit.access_log_boot b")
        .fetch_one(&mut *conn)
        .await?;
    Ok(token)
}

/// The running watch of one gathered writer.
#[derive(Debug)]
pub(super) struct Watch {
    retire: mpsc::Sender<oneshot::Sender<()>>,
}

impl Watch {
    /// Starts the watch of `exposure` over `pool` on the running runtime.
    pub(super) fn spawn(
        pool: sqlx::PgPool,
        exposure: std::sync::Arc<Exposure>,
        known: std::sync::Arc<Known>,
    ) -> Self {
        let (retire, retired) = mpsc::channel(1);
        tokio::spawn(watch(pool, exposure, known, retired));
        Self { retire }
    }

    /// Stops the watch once every kept entry is durable and its row is gone.
    pub(super) async fn retire(&self) {
        let (done, finished) = oneshot::channel();
        if self.retire.send(done).await.is_ok() {
            // NOTE: our own design (#7674), a watch that ended already has nothing to finish.
            drop(finished.await);
        }
    }
}

/// What one watch knows between its rounds.
#[derive(Debug)]
struct Round {
    run: uuid::Uuid,
    boot: Option<uuid::Uuid>,
    durable_through: jiff::Timestamp,
    marked: Option<tokio::time::Instant>,
    /// The connection the watch flushes on, kept while it flushes round
    /// after round.
    conn: Option<Checkout>,
}

/// The watch's loop until it is retired.
async fn watch(
    pool: sqlx::PgPool,
    exposure: std::sync::Arc<Exposure>,
    known: std::sync::Arc<Known>,
    mut retired: mpsc::Receiver<oneshot::Sender<()>>,
) {
    let mut round = Round {
        run: uuid::Uuid::now_v7(),
        boot: None,
        durable_through: jiff::Timestamp::now(),
        marked: None,
        conn: None,
    };
    // NOTE: our own design (#7674), the token is read before the first answer where it can be,
    // so a crash before the first round is told from a first sight of the server.
    if let Ok(mut conn) = acquire(&pool).await {
        round.boot = boot_token(&mut conn).await.ok();
        if let Some(token) = round.boot {
            exposure.seen(token);
        }
    }
    loop {
        let wait = if exposure.newest().is_some() {
            ACTIVE
        } else {
            IDLE
        };
        tokio::select! {
            done = retired.recv() => {
                if let Err(error) = finish(&pool, &exposure, &known, &mut round).await {
                    tracing::error!(%error, "the access-log writer could not confirm its last entries durable");
                }
                if let Some(done) = done {
                    // NOTE: our own design (#7674), a caller that stopped waiting needs no answer.
                    let _gone = done.send(());
                }
                return;
            }
            () = exposure.wake.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
        if let Err(error) = tick(&pool, &exposure, &known, &mut round).await {
            tracing::warn!(%error, "the access-log durability watch runs again");
        }
    }
}

/// One round on the watch's connection, which it keeps while it flushes:
/// [`settle`], and the connection closed when the round failed.
async fn tick(
    pool: &sqlx::PgPool,
    exposure: &Exposure,
    known: &Known,
    round: &mut Round,
) -> Result<(), AccessLogError> {
    let mut conn = match round.conn.take() {
        Some(conn) => conn,
        None => acquire(pool).await?,
    };
    match settle(&mut conn, exposure, known, round).await {
        Ok(flushed) => {
            if flushed {
                round.conn = Some(conn);
            }
            Ok(())
        }
        Err(error) => {
            conn.close_on_drop();
            Err(error)
        }
    }
}

/// Flushes through every kept entry and forgets them, writes again what a
/// crash took, and marks the row when due; returns whether it flushed.
async fn settle(
    conn: &mut PgConnection,
    exposure: &Exposure,
    known: &Known,
    round: &mut Round,
) -> Result<bool, AccessLogError> {
    let at = jiff::Timestamp::now();
    let newest = exposure.newest();
    let (_, token): (Option<String>, Option<uuid::Uuid>) =
        sqlx::query_as(if newest.is_some() { FLUSH } else { TOKEN })
            .fetch_one(&mut *conn)
            .await?;
    let token = match token {
        Some(token) => token,
        None => boot_token(conn).await?,
    };
    if round.boot.is_some_and(|seen| seen != token) {
        redo(conn, exposure, known).await?;
    } else if let Some(through) = newest {
        exposure.confirm(through);
    }
    round.durable_through = at;
    round.boot = Some(token);
    exposure.seen(token);
    let due = if exposure.newest().is_some() {
        MARK
    } else {
        IDLE
    };
    if round.marked.is_none_or(|marked| marked.elapsed() >= due) {
        mark(conn, round).await?;
        round.marked = Some(tokio::time::Instant::now());
    }
    Ok(newest.is_some())
}

/// Writes every kept entry the log no longer holds again, flushed before it
/// returns; a failed write keeps them for the next round.
async fn redo(
    conn: &mut PgConnection,
    exposure: &Exposure,
    known: &Known,
) -> Result<(), AccessLogError> {
    let entries = exposure.take();
    let uids: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.derived.uid.clone())
        .collect();
    let present: Vec<String> = match sqlx::query_scalar(
        "SELECT e.uid::text FROM audit.access_log_entry e WHERE e.uid = ANY($1::uuid[])",
    )
    .bind(&uids)
    .fetch_all(&mut *conn)
    .await
    {
        Ok(present) => present,
        Err(error) => {
            exposure.restore(entries);
            return Err(error.into());
        }
    };
    let present: BTreeSet<String> = present.into_iter().collect();
    let missing: Vec<IntakeEntry> = entries
        .into_iter()
        .filter(|entry| {
            entry
                .derived
                .uid
                .as_ref()
                .is_none_or(|uid| !present.contains(uid))
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    tracing::warn!(
        entries = missing.len(),
        "a database crash took access-log entries answered before their flush; they are written again"
    );
    match write_known(conn, known, &missing, None, ReadDurability::BeforeAnswer).await {
        Ok(()) => Ok(()),
        Err(error) => {
            exposure.restore(missing);
            Err(error)
        }
    }
}

/// Records how far this writer's answers are durable.
async fn mark(conn: &mut PgConnection, round: &Round) -> Result<(), AccessLogError> {
    let Some(boot) = round.boot else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO audit.access_log_durability (run_id, boot_token, durable_through, last_seen) \
         VALUES ($1, $2, $3::text::timestamptz, pg_catalog.now()) \
         ON CONFLICT (run_id) DO UPDATE SET boot_token = excluded.boot_token, \
           durable_through = excluded.durable_through, last_seen = excluded.last_seen",
    )
    .bind(round.run)
    .bind(boot)
    .bind(round.durable_through.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The last round, then the row removed in a commit flushed before it
/// returns, which flushes every entry this writer answered before it.
async fn finish(
    pool: &sqlx::PgPool,
    exposure: &Exposure,
    known: &Known,
    round: &mut Round,
) -> Result<(), AccessLogError> {
    tick(pool, exposure, known, round).await?;
    let mut conn = match round.conn.take() {
        Some(conn) => conn,
        None => acquire(pool).await?,
    };
    let mut tx = sqlx::Connection::begin(&mut *conn).await?;
    sqlx::query("SET LOCAL synchronous_commit = on")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM audit.access_log_durability WHERE run_id = $1")
        .bind(round.run)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    drop(exposure.take());
    Ok(())
}

#[cfg(test)]
#[path = "redo_tests.rs"]
mod tests;
