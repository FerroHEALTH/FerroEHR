// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences, as the service raises and checks them (#6851, #6854).
//!
//! A change of the party copies answers only once the fences of the parties
//! it changed are raised in the clinical database and every clinical
//! transaction in flight when they were raised has ended
//! ([`FerroEhrService::answer_fences`]): a commit statement that started
//! before cannot see them, so it lands before the answer, and one that
//! starts after reads them. Where the party domain shares the clinical
//! database its commit raised them itself; elsewhere the service copies them,
//! holding one pool's connection at a time. A reconciler copies what a crash
//! left, at boot and on the upkeep's cadence. A guarded commit checks the
//! fences of the parties its decision read ([`FerroEhrService::fenced`]).
//! No openEHR spec governs the copies or their fences: our own design.

use std::time::Duration;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::party_binding::fence::{self, FenceKey};
use crate::storage::error::StorageError;
use crate::storage::version_repo::fence::FenceHeld;

use super::FerroEhrService;

/// The bound on the wait for the clinical transactions in flight when a
/// fence was raised, when the clinical session runs without a
/// `statement_timeout`.
const UNBOUNDED_WAIT: Duration = Duration::from_secs(60);

/// The longest pause between two looks at the transactions waited on.
const LONGEST_PAUSE: Duration = Duration::from_millis(50);

/// The fences of a change were raised, and the clinical transactions in
/// flight then did not end within the bound.
#[derive(Debug, thiserror::Error)]
#[error(
    "the clinical transactions in flight when the access fences were raised did not end in time"
)]
struct InFlight;

/// The fences of a change could not be raised in the clinical database.
#[derive(Debug, thiserror::Error)]
#[error("the access fences of a change could not be raised")]
struct Unraised(#[source] StorageError);

/// The message of the `503` a change answers when its fences are not raised
/// or the wait for them does not end in time.
const UNRAISED: &str = "the change is stored, and the access state it moves is still being \
                        raised; ask again shortly";

impl FerroEhrService {
    /// The key of the fence digests, read once on the party pool, a first
    /// one drawn when the store holds none.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or the key
    /// cannot be drawn; a failed read is not kept.
    pub async fn fence_key(&self) -> Result<FenceKey, StorageError> {
        // NOTE: our own design (#6027), a request waiting on another's first read keeps no
        // connection meanwhile.
        crate::db::acquire::awaiting(self.fence_key.get_or_try_init(|| async {
            fence::key(&mut *acquire(&self.demographic_pool).await?).await
        }))
        .await
        .cloned()
    }

    /// Prepares the fences at boot: reads the key, sets whether party changes
    /// raise their fences through the clinical door, from the database the
    /// clinical pool serves, and copies what a crash left uncopied. A boot that cannot
    /// read the key refuses to start.
    ///
    /// # Errors
    /// [`StorageError`] when either pool does not answer or the key cannot be
    /// read or drawn.
    pub async fn prepare_fences(&self) -> Result<(), StorageError> {
        self.fence_key().await?;
        let clinical: (String, String) = sqlx::query_as(
            "SELECT s.system_identifier::text, current_database()::text FROM pg_control_system() s",
        )
        .fetch_one(&mut *acquire(&self.pool).await?)
        .await?;
        let door = fence::set_mode(&mut *acquire(&self.demographic_pool).await?, &clinical).await?;
        // NOTE: tokio OnceCell::set, a second boot of one service keeps the mode it read first.
        match self.fence_door.set(door) {
            Ok(()) | Err(_) => {}
        }
        self.raise_fences().await
    }

    /// Copies the fences the clinical database has not seen from the party
    /// store, a page at a time, holding one pool's connection at a time, and
    /// notes them copied once they are raised.
    ///
    /// # Errors
    /// [`StorageError`] when either pool does not answer; the rows stay for
    /// the next round.
    pub async fn raise_fences(&self) -> Result<(), StorageError> {
        loop {
            let uncopied = fence::uncopied(&mut *acquire(&self.demographic_pool).await?).await?;
            if uncopied.parties.is_empty() {
                return Ok(());
            }
            let full = i64::try_from(uncopied.parties.len()).is_ok_and(|n| n >= fence::PAGE);
            sqlx::query(
                "INSERT INTO access_fence AS f (key, revision, xact) \
                 SELECT t.key, t.revision, t.xact::xid8 \
                 FROM unnest($1::bytea[], $2::bigint[], $3::text[]) AS t (key, revision, xact) \
                 ON CONFLICT (key) DO UPDATE SET revision = EXCLUDED.revision, xact = EXCLUDED.xact \
                  WHERE EXCLUDED.revision > f.revision",
            )
            .bind(&uncopied.keys)
            .bind(&uncopied.revisions)
            .bind(&uncopied.xacts)
            .execute(&mut *acquire(&self.pool).await?)
            .await?;
            self.seams.after_fence_copy().await;
            fence::copied(&mut *acquire(&self.demographic_pool).await?, &uncopied).await?;
            if !full {
                return Ok(());
            }
        }
    }

    /// Answers a request that changed the party copies only once their
    /// fences hold: copied, where party commits do not raise them through the
    /// clinical door, and every clinical transaction in flight when they were
    /// raised ended.
    ///
    /// # Errors
    /// A retryable `503` when the fences cannot be raised or the wait does not
    /// end within the bound; the change itself is stored.
    pub async fn answer_fences(&self) -> Result<(), ServiceError> {
        if !self.fence_door.get().copied().unwrap_or(false) {
            self.raise_fences()
                .await
                .map_err(|error| ServiceError::overloaded(UNRAISED, Unraised(error)))?;
        }
        self.drain_in_flight().await
    }

    /// Waits until every clinical transaction in progress now has ended, at
    /// most the clinical session's `statement_timeout` (a commit statement
    /// cannot run longer), holding no connection between two looks.
    ///
    /// The first look takes a transaction id above every one assigned before
    /// it and the ids its snapshot lists in progress; a snapshot lists only
    /// the ids below its `xmax` (PostgreSQL 19, "Transaction ID and Snapshot
    /// Information Functions"), so the next look adds those from that `xmax`
    /// up to the id taken, which its own snapshot lists.
    ///
    /// # Errors
    /// A retryable `503` when a look fails or the bound passes.
    async fn drain_in_flight(&self) -> Result<(), ServiceError> {
        let unraised = |error: StorageError| ServiceError::overloaded(UNRAISED, Unraised(error));
        let (mut running, xmax, taken, timeout): (Vec<String>, String, String, f64) =
            sqlx::query_as(
                "SELECT ARRAY(SELECT x::text FROM pg_snapshot_xip(pg_current_snapshot()) x \
                              WHERE pg_xact_status(x) = 'in progress'), \
                        pg_snapshot_xmax(pg_current_snapshot())::text, pg_current_xact_id()::text, \
                        EXTRACT(EPOCH FROM current_setting('statement_timeout')::interval)::float8",
            )
            .fetch_one(
                &mut *acquire(&self.pool)
                    .await
                    .map_err(StorageError::from)
                    .map_err(unraised)?,
            )
            .await
            .map_err(StorageError::from)
            .map_err(unraised)?;
        let mut gap = (xmax != taken).then_some((xmax, taken));
        let bound = if timeout > 0.0 {
            Duration::try_from_secs_f64(timeout).unwrap_or(UNBOUNDED_WAIT) + LONGEST_PAUSE
        } else {
            UNBOUNDED_WAIT
        };
        let deadline = tokio::time::Instant::now() + bound;
        let mut pause = Duration::from_millis(1);
        while !running.is_empty() || gap.is_some() {
            if !running.is_empty() {
                if tokio::time::Instant::now() >= deadline {
                    return Err(ServiceError::overloaded(UNRAISED, InFlight));
                }
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(LONGEST_PAUSE);
            }
            let (from, below) = gap.take().unzip();
            // NOTE: PostgreSQL 19 pg_xact_status, NULL for a transaction too old to report, which has ended.
            running = sqlx::query_scalar(
                "SELECT ARRAY(SELECT x::text FROM unnest($1::text[]::xid8[]) x \
                              WHERE pg_xact_status(x) = 'in progress' \
                              UNION \
                              SELECT x::text FROM pg_snapshot_xip(pg_current_snapshot()) x \
                              WHERE x >= $2::xid8 AND x < $3::xid8 \
                                AND pg_xact_status(x) = 'in progress')",
            )
            .bind(&running)
            .bind(from)
            .bind(below)
            .fetch_one(
                &mut *acquire(&self.pool)
                    .await
                    .map_err(StorageError::from)
                    .map_err(unraised)?,
            )
            .await
            .map_err(StorageError::from)
            .map_err(unraised)?;
        }
        Ok(())
    }

    /// What a guarded write of the running request checks: the party store
    /// snapshot its decision rested on and the digests, under `key`, of the
    /// parties it read the copies by; `None` when it decided on no party
    /// copy.
    #[must_use]
    pub(in crate::service) fn fenced(key: &FenceKey) -> Option<Box<FenceHeld>> {
        crate::party_binding::request::decided_on().map(|decided| {
            let keys = decided
                .parties
                .iter()
                .map(|party| key.digest(*party))
                .collect();
            Box::new(FenceHeld {
                snapshot: decided.fence,
                keys,
            })
        })
    }
}
