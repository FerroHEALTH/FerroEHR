// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One store and its journal: the acts that wait are copied out, and the two
//! are compared.
//!
//! The row lock of `withdrawal_head` gives the lines of every server process
//! one order. A line is written only after the line the store names is seen in
//! the directory, so a process that has another directory writes nothing. A
//! crash between the file and the commit leaves a line whose act still waits,
//! and the next copy takes it over. No openEHR spec governs it: our own design
//! (#8361).

use std::collections::BTreeSet;
use std::sync::Arc;

use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use super::journal::{Act, Journal, JournalError, Open, Sealed, State};
use crate::db::acquire::acquire;
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// Takes the erasures of the clinical store up in `withdrawal`: the row a deletion
/// leaves in `ehr_deletion` is its note. The id is a digest of that row, so a
/// restored store that takes it up again names the act as the journal does.
const TAKE_UP_CLINICAL: &str = "WITH d AS (UPDATE ehr_deletion SET journaled = true \
     WHERE NOT journaled RETURNING ehr_id, deleted_at) \
     INSERT INTO withdrawal (id, made_at, kind, ehr_id) \
     SELECT md5(ehr_id::text || extract(epoch FROM deleted_at)::text)::uuid, deleted_at, \
            'ehr_erased', ehr_id FROM d ORDER BY deleted_at \
     ON CONFLICT (id) DO NOTHING";

/// Takes the acts on parties up in `withdrawal`, out of `withdrawal_note`: an
/// erasure, and a version by its state (RM common master06 §Version Lifecycle).
const TAKE_UP_PARTY: &str = "WITH n AS (DELETE FROM withdrawal_note \
     RETURNING id, made_at, object_id, lifecycle_state) \
     INSERT INTO withdrawal (id, made_at, kind, object_id) \
     SELECT id, made_at, CASE WHEN lifecycle_state IS NULL THEN 'party_erased' \
                              WHEN lifecycle_state = '523' THEN 'party_deleted' \
                              WHEN lifecycle_state IN ('800', '801') THEN 'party_inactive' \
                              ELSE 'party_changed' END, object_id \
       FROM n ORDER BY made_at \
     ON CONFLICT (id) DO NOTHING";

/// The most acts one transaction copies.
const BATCH: i64 = 200;

/// Why a store and its journal were not brought together.
#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    /// A statement failed.
    #[error("the store of the withdrawals failed")]
    Store(#[from] StorageError),
    /// The journal cannot be used.
    #[error(transparent)]
    Journal(#[from] JournalError),
    /// The file work was cut off.
    #[error("the work on the journal of withdrawals was cut off")]
    Cut(#[from] tokio::task::JoinError),
    /// A journal is begun anew in an empty directory alone.
    #[error("{0} holds a journal: move it away and keep it, then run this again")]
    Full(std::path::PathBuf),
    /// The store and the journal are not of one history.
    #[error("{0}")]
    Apart(Standing),
}

impl From<sqlx::Error> for CopyError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

/// How a store stands to its journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The newest line of the journal is the one the store names, or of an act
    /// that still waits in the store.
    Even,
    /// The journal goes on after the store: the database was restored.
    Restored {
        /// The newest line the store knows.
        store: u64,
        /// The newest line of the journal.
        journal: u64,
    },
    /// The store knows a line the journal does not hold: the journal is an
    /// older copy, or another directory.
    JournalBehind {
        /// The newest line the store knows.
        store: u64,
        /// The newest line of the journal; 0 for an empty one.
        journal: u64,
        /// When the newest act the journal holds was done.
        until: Option<jiff::Timestamp>,
    },
    /// Another line stands at the number the store names: two databases wrote
    /// into one directory.
    Forked {
        /// The line.
        number: u64,
    },
    /// A replay was begun and has not put everything in force again.
    Owed {
        /// The acts that are left.
        acts: u64,
    },
}

impl std::fmt::Display for Standing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Even => f.write_str("the store and its journal of withdrawals agree"),
            Self::Restored { store, journal } => write!(
                f,
                "this database was restored: it ends at line {store} of the journal of \
                 withdrawals, which goes on to line {journal}. Erasures, restrictions, opt-outs \
                 and ended accesses of these lines are not in force here, so nothing is served. \
                 Run `ferroehr recovery replay --journal --operator NAME`"
            ),
            Self::JournalBehind {
                store,
                journal,
                until,
            } => {
                write!(
                    f,
                    "the journal in this directory ends at line {journal} and this database names \
                     line {store}: it is another directory or an older copy. Nobody can say from \
                     it what was withdrawn since "
                )?;
                match until {
                    Some(until) => write!(f, "{until}")?,
                    None => f.write_str("its beginning")?,
                }
                f.write_str(
                    ", so nothing is served. Put the newest copy of the journal back; without \
                     one move the directory away, keep it, and run `ferroehr recovery accept-gap \
                     --operator NAME`",
                )
            }
            Self::Forked { number } => write!(
                f,
                "line {number} of this directory is not the one this database wrote: two databases \
                 use one [recovery] journal_dir, so nothing is served. Give each database a \
                 directory of its own; when the lines of this one are lost, use an empty directory \
                 and run `ferroehr recovery accept-gap --operator NAME`"
            ),
            Self::Owed { acts } => write!(
                f,
                "a replay after a restore left {acts} withdrawals that are not in force, so \
                 nothing is served. Run `ferroehr recovery replay --journal --operator NAME` again and \
                 apply its plan; close what you did by hand with `ferroehr recovery close --journal \
                 --acts FILE --reason REASON --operator NAME`"
            ),
        }
    }
}

/// One store with its journal.
#[derive(Debug, Clone)]
pub struct Store {
    pub(super) pool: PgPool,
    pub(super) journal: Arc<Journal>,
}

/// An act that waits for its line.
struct Waiting {
    seq: i64,
    kind: String,
    ehr_id: Option<Uuid>,
    object_id: Option<Uuid>,
    id: Uuid,
    at: jiff::Timestamp,
}

impl Store {
    /// The store behind `pool` with `journal`.
    #[must_use]
    pub const fn new(pool: PgPool, journal: Arc<Journal>) -> Self {
        Self { pool, journal }
    }

    pub(super) async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Journal) -> Result<T, JournalError> + Send + 'static,
    ) -> Result<T, CopyError> {
        let journal = Arc::clone(&self.journal);
        Ok(tokio::task::spawn_blocking(move || work(&journal)).await??)
    }

    /// Compares the store with its journal, and changes neither.
    ///
    /// # Errors
    /// The store or the directory does not answer, or a line is damaged.
    pub async fn standing(&self) -> Result<Standing, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let row = sqlx::query(
            "SELECT h.number, h.digest, \
                    (SELECT count(*) FROM withdrawal WHERE owed) AS owed, \
                    ARRAY(SELECT id FROM withdrawal WHERE number IS NULL) AS waiting \
               FROM withdrawal_head h",
        )
        .fetch_one(&mut *conn)
        .await?;
        drop(conn);
        let owed = row.try_get::<i64, _>("owed")?.unsigned_abs();
        if owed > 0 {
            return Ok(Standing::Owed { acts: owed });
        }
        let waiting: Vec<Uuid> = row.try_get("waiting")?;
        self.compared(
            row.try_get::<i64, _>("number")?.unsigned_abs(),
            row.try_get("digest")?,
            waiting.into_iter().collect(),
        )
        .await
    }

    /// How the journal stands to a store whose newest line is `number` with
    /// `digest`, and in which the acts `waiting` have none.
    pub(super) async fn compared(
        &self,
        number: u64,
        digest: String,
        waiting: BTreeSet<Uuid>,
    ) -> Result<Standing, CopyError> {
        self.on_disk(move |journal| {
            let newest = journal.numbers()?.last().copied().unwrap_or(0);
            if number > 0 {
                match journal.open_part(number)? {
                    Some((_, held)) if held == digest => {
                        // Another key is found before a line is sealed under it.
                        journal.sealed_part(number)?;
                    }
                    Some(_) => return Ok(Standing::Forked { number }),
                    // Older lines went with [`Store::forget`], so the backup is older than they.
                    None if newest > number && journal.open_part(newest)?.is_some() => {
                        return Ok(Standing::Restored {
                            store: number,
                            journal: newest,
                        });
                    }
                    None => {
                        let until = journal.open_part(newest)?.map(|(open, _)| open.at);
                        return Ok(Standing::JournalBehind {
                            store: number,
                            journal: newest,
                            until,
                        });
                    }
                }
            }
            for ahead in number.saturating_add(1)..=newest {
                let known = journal
                    .open_part(ahead)?
                    .is_some_and(|(open, _)| waiting.contains(&open.id));
                if !known {
                    return Ok(Standing::Restored {
                        store: number,
                        journal: newest,
                    });
                }
            }
            Ok(Standing::Even)
        })
        .await
    }

    /// Notes in the store that its journal began, so that the journal holds a
    /// line from the first start on and another, empty directory is told apart.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn begin(&self) -> Result<(), CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        // The row lock keeps two starting processes from noting it twice.
        sqlx::query("SELECT number FROM withdrawal_head FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO withdrawal (kind) SELECT 'start' \
              WHERE NOT EXISTS (SELECT 1 FROM withdrawal WHERE kind = 'start') \
                AND (SELECT number FROM withdrawal_head) = 0",
        )
        .execute(&mut *tx)
        .await?;
        // NOTE: our own design (#5762), the start of a journal is no request's act.
        tx.commit().await?;
        Ok(())
    }

    /// Whether the store is the clinical one.
    fn clinical(&self) -> bool {
        self.name() == "clinical"
    }

    /// Whether an act waits to be copied. It reads the store alone, so a server
    /// asks it often.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn waits(&self) -> Result<bool, CopyError> {
        let waits = if self.clinical() {
            "SELECT EXISTS (SELECT 1 FROM withdrawal WHERE number IS NULL) \
                 OR EXISTS (SELECT 1 FROM ehr_deletion WHERE NOT journaled)"
        } else {
            "SELECT EXISTS (SELECT 1 FROM withdrawal WHERE number IS NULL) \
                 OR EXISTS (SELECT 1 FROM withdrawal_note)"
        };
        Ok(sqlx::query_scalar(waits)
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?)
    }

    /// Copies every act that waits to the journal, in the order they were
    /// done, and returns how many.
    ///
    /// # Errors
    /// The store or the journal fails, or the two are not of one history. What
    /// was not copied waits.
    pub async fn copy(&self) -> Result<u64, CopyError> {
        let taken_up = if self.clinical() {
            TAKE_UP_CLINICAL
        } else {
            TAKE_UP_PARTY
        };
        // Committed on its own, so an act keeps its id whatever becomes of the copy.
        sqlx::query(taken_up)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        let mut copied = 0_u64;
        loop {
            let batch = self.copy_batch(false).await?;
            copied = copied.saturating_add(batch);
            if batch < BATCH.unsigned_abs() {
                return Ok(copied);
            }
        }
    }

    /// Copies the next acts that wait. A journal that is begun `anew` is empty, and
    /// goes on from the line the store names.
    pub(super) async fn copy_batch(&self, anew: bool) -> Result<u64, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let (number, mut digest): (i64, String) =
            sqlx::query_as("SELECT number, digest FROM withdrawal_head FOR UPDATE")
                .fetch_one(&mut *tx)
                .await?;
        let waiting = waiting(&mut tx).await?;
        if waiting.is_empty() {
            return Ok(0);
        }
        let ids = sqlx::query_scalar("SELECT id FROM withdrawal WHERE number IS NULL")
            .fetch_all(&mut *tx)
            .await?;
        let mut number = number.unsigned_abs();
        let standing = self
            .compared(number, digest.clone(), ids.into_iter().collect())
            .await?;
        if standing != Standing::Even && !anew {
            return Err(CopyError::Apart(standing));
        }
        let mut copied = 0_u64;
        for act in waiting {
            number = number.saturating_add(1);
            let line = Act {
                id: act.id,
                at: act.at,
                replaces: replaced(&mut tx, &act).await?,
                sealed: Sealed {
                    state: state_of(&mut tx, &act).await?,
                    kind: act.kind,
                    ehr_id: act.ehr_id,
                    object_id: act.object_id,
                },
            };
            digest = self
                .on_disk(move |journal| match journal.open_part(number)? {
                    // A crash left the line of this very act.
                    Some((Open { id, .. }, held)) if id == line.id => {
                        journal.replace(number, &line.replaces)?;
                        Ok(held)
                    }
                    _ => journal.append(number, &digest, &line),
                })
                .await?;
            sqlx::query("UPDATE withdrawal SET number = $2 WHERE seq = $1")
                .bind(act.seq)
                .bind(i64::try_from(number).unwrap_or(i64::MAX))
                .execute(&mut *tx)
                .await?;
            copied = copied.saturating_add(1);
        }
        sqlx::query("UPDATE withdrawal_head SET number = $1, digest = $2, refusing = false")
            .bind(i64::try_from(number).unwrap_or(i64::MAX))
            .bind(&digest)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), the numbers of acts that are recorded already.
        tx.commit().await?;
        Ok(copied)
    }

    /// Says in the store whether the journal can be written: while `refusing`,
    /// the clinical store refuses a withdrawal before it is committed.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn set_refusing(&self, refusing: bool) -> Result<(), CopyError> {
        sqlx::query("UPDATE withdrawal_head SET refusing = $1 WHERE refusing <> $1")
            .bind(refusing)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }
}

/// The next acts that wait, oldest first.
async fn waiting(tx: &mut PgConnection) -> Result<Vec<Waiting>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT seq, id, made_at, kind, ehr_id, object_id FROM withdrawal \
          WHERE number IS NULL ORDER BY seq LIMIT $1",
    )
    .bind(BATCH)
    .fetch_all(tx)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Waiting {
                seq: row.try_get("seq")?,
                id: row.try_get("id")?,
                at: row.try_get::<jiff_sqlx::Timestamp, _>("made_at")?.to_jiff(),
                kind: row.try_get("kind")?,
                ehr_id: row.try_get("ehr_id")?,
                object_id: row.try_get("object_id")?,
            })
        })
        .collect()
}

/// The lines `act` takes the place of: every one of its party, every one of an
/// erased EHR, else those of its kind on the same object.
async fn replaced(tx: &mut PgConnection, act: &Waiting) -> Result<BTreeSet<u64>, sqlx::Error> {
    if act.ehr_id.is_none() && act.object_id.is_none() {
        return Ok(BTreeSet::new());
    }
    let numbers: Vec<i64> = sqlx::query_scalar(
        "SELECT number FROM withdrawal \
          WHERE number IS NOT NULL \
            AND (($2::uuid IS NULL AND object_id = $3) \
              OR ($1 = 'ehr_erased' AND ehr_id = $2) \
              OR (kind = $1 AND ehr_id = $2 AND object_id IS NOT DISTINCT FROM $3))",
    )
    .bind(&act.kind)
    .bind(act.ehr_id)
    .bind(act.object_id)
    .fetch_all(tx)
    .await?;
    Ok(numbers.into_iter().map(i64::unsigned_abs).collect())
}

/// What is in force now where `act` was done; `None` where its ids say all of
/// it, and where the record is gone.
///
/// It is the state at the copy and not at the act: an object that comes back
/// from the archive is noted too, and what was changed since has a later line.
async fn state_of(tx: &mut PgConnection, act: &Waiting) -> Result<Option<State>, StorageError> {
    match act.kind.as_str() {
        "restriction" => {
            let row = sqlx::query(
                "SELECT vo_id, ground, requested_at, lifted_at FROM restriction WHERE id = $1",
            )
            .bind(act.object_id)
            .fetch_optional(tx)
            .await?;
            let Some(row) = row else { return Ok(None) };
            Ok(Some(State::Restriction {
                object: row.try_get("vo_id")?,
                ground: row.try_get("ground")?,
                requested_at: row
                    .try_get::<jiff_sqlx::Timestamp, _>("requested_at")?
                    .to_jiff(),
                lifted_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("lifted_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
            }))
        }
        "research_objection" => {
            let row = sqlx::query(
                "SELECT research_objected_at, research_objection_ground FROM ehr WHERE id = $1",
            )
            .bind(act.ehr_id)
            .fetch_optional(tx)
            .await?;
            let Some(row) = row else { return Ok(None) };
            Ok(Some(State::ResearchObjection {
                objected_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("research_objected_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                ground: row.try_get("research_objection_ground")?,
            }))
        }
        "ehr_flags" => {
            let flags: Option<(bool, bool)> =
                sqlx::query_as("SELECT is_queryable, is_modifiable FROM ehr WHERE id = $1")
                    .bind(act.ehr_id)
                    .fetch_optional(tx)
                    .await?;
            Ok(flags.map(|(is_queryable, is_modifiable)| State::EhrFlags {
                is_queryable,
                is_modifiable,
            }))
        }
        "access_settings" | "party_changed" | "party_inactive" => {
            version_state(tx, act.object_id).await
        }
        _ => Ok(None),
    }
}

/// The kind and lifecycle state of the latest version of `object`, with its
/// content where an access hangs on it. A PERSON's content, which holds a
/// name, is never read.
async fn version_state(
    tx: &mut PgConnection,
    object: Option<Uuid>,
) -> Result<Option<State>, StorageError> {
    let row = sqlx::query(
        "SELECT v.kind, v.lifecycle_state, \
                CASE WHEN v.kind IN ('EHR_ACCESS', 'ROLE', 'GROUP', 'PARTY_RELATIONSHIP') \
                     THEN v.body END AS body \
           FROM vo_head h \
           JOIN version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
          WHERE h.vo_id = $1",
    )
    .bind(object)
    .fetch_optional(tx)
    .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(State::Version {
        class: row.try_get("kind")?,
        lifecycle_state: row.try_get("lifecycle_state")?,
        content: body_of(&row, "body")?,
    }))
}
