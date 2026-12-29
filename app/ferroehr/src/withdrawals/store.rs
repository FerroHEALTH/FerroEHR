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

/// The erasures of the clinical store that are not taken up in `withdrawal`: the row
/// a deletion leaves in `ehr_deletion` is its note.
const ERASED: &str = "SELECT ehr_id, deleted_at FROM ehr_deletion WHERE NOT journaled \
     ORDER BY deleted_at FOR UPDATE";

/// Takes them up, each under the name [`Journal::name`] gives it, so a restored store
/// that takes it up again names the act as the journal does.
const TAKE_UP_CLINICAL: &str = "WITH n AS (SELECT * FROM \
        unnest($1::uuid[], $2::uuid[], $3::timestamptz[]) AS n (id, ehr_id, at)), \
     d AS (UPDATE ehr_deletion d SET journaled = true FROM n WHERE d.ehr_id = n.ehr_id) \
     INSERT INTO withdrawal (id, made_at, kind, ehr_id) \
     SELECT id, at, 'ehr_erased', ehr_id FROM n ORDER BY at \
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
    /// No journal of this store ever began, and it holds records: whether it was
    /// restored cannot be told from it.
    NotBegun,
    /// A journal was kept and then no longer: `[recovery]` was taken out.
    Stopped {
        /// From when nobody can say what was withdrawn.
        since: Option<jiff::Timestamp>,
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
            Self::NotBegun => f.write_str(
                "no journal of withdrawals was ever kept for this database, which holds records. \
                 It is a server that begins to keep one, or a restored backup of before: nobody \
                 can tell from it, so nothing is served. After a restore ask the audit repository \
                 first what was withdrawn since the backup. Then run `ferroehr recovery accept-gap \
                 --operator NAME`",
            ),
            Self::Stopped { since } => {
                f.write_str("this database kept a journal of withdrawals and then none")?;
                if let Some(since) = since {
                    write!(f, " from {since} on")?;
                }
                f.write_str(
                    ". Nobody can say what was withdrawn since, so nothing is served. Move the \
                     directory away, keep it, and run `ferroehr recovery accept-gap --operator NAME`",
                )
            }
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
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let known = known(&mut tx).await?;
        if !known.owed.is_empty() {
            let acts = u64::try_from(known.owed.len()).unwrap_or(u64::MAX);
            return Ok(Standing::Owed { acts });
        }
        // The lock is held to the end, so no other process writes a line meanwhile.
        let standing = self.compared(&known).await?;
        drop(tx);
        Ok(standing)
    }

    /// How the journal stands to a store that holds what `known` says.
    pub(super) async fn compared(&self, known: &Known) -> Result<Standing, CopyError> {
        let known = known.clone();
        self.on_disk(move |journal| {
            let Known {
                number,
                digest,
                waiting,
                kept,
                stopped_at,
                ..
            } = known;
            if number > 0 && !kept {
                return Ok(Standing::Stopped { since: stopped_at });
            }
            let newest = journal.numbers()?.last().copied().unwrap_or(0);
            if number == 0 && newest == 0 && !kept {
                return Ok(Standing::NotBegun);
            }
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

    /// Begins the journal of a store that holds no record yet, so that the journal
    /// holds a line from the first start on and another, empty directory is told
    /// apart. A store that holds one stays [`Standing::NotBegun`]: that it was not
    /// restored is a person's word ([`Store::begin_anew`]).
    ///
    /// # Errors
    /// The statement fails.
    pub async fn begin(&self) -> Result<(), CopyError> {
        let holds = if self.clinical() {
            "EXISTS (SELECT 1 FROM ehr) OR EXISTS (SELECT 1 FROM ehr_deletion)"
        } else {
            "EXISTS (SELECT 1 FROM vo_head)"
        };
        // The row lock of the update keeps two starting processes from noting it twice.
        let begun = format!(
            "WITH h AS (UPDATE withdrawal_head SET kept = true \
              WHERE number = 0 AND NOT kept AND NOT ({holds}) RETURNING number) \
             INSERT INTO withdrawal (kind) SELECT 'start' FROM h"
        );
        // NOTE: our own design (#5762), the start of a journal is no request's act.
        sqlx::query(sqlx::AssertSqlSafe(begun))
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }

    /// Whether the store is the clinical one.
    pub(super) fn clinical(&self) -> bool {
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
        // Committed on its own, so an act keeps its id whatever becomes of the copy.
        if self.clinical() {
            self.take_up_erased().await?;
        } else {
            sqlx::query(TAKE_UP_PARTY)
                .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
                .await?;
        }
        let mut copied = 0_u64;
        loop {
            let batch = self.copy_batch(false).await?;
            copied = copied.saturating_add(batch);
            if batch < BATCH.unsigned_abs() {
                return Ok(copied);
            }
        }
    }

    async fn take_up_erased(&self) -> Result<(), CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let erased: Vec<(Uuid, jiff_sqlx::Timestamp)> =
            sqlx::query_as(ERASED).fetch_all(&mut *tx).await?;
        if erased.is_empty() {
            return Ok(());
        }
        let names: Vec<Uuid> = erased
            .iter()
            .map(|(ehr, at)| self.journal.name(*ehr, at.to_jiff()))
            .collect();
        let (ehrs, times): (Vec<Uuid>, Vec<jiff_sqlx::Timestamp>) = erased.into_iter().unzip();
        sqlx::query(TAKE_UP_CLINICAL)
            .bind(names)
            .bind(ehrs)
            .bind(times)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), the names of acts that are recorded already.
        tx.commit().await?;
        Ok(())
    }

    /// Copies the next acts that wait. A journal that is begun `anew` is empty, and
    /// goes on from the line the store names.
    pub(super) async fn copy_batch(&self, anew: bool) -> Result<u64, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        sqlx::query("SELECT number FROM withdrawal_head FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        let known = known(&mut tx).await?;
        let waiting = waiting(&mut tx).await?;
        if waiting.is_empty() {
            return Ok(0);
        }
        let standing = self.compared(&known).await?;
        let (mut number, mut digest) = (known.number, known.digest);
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

/// What a store says of itself and its journal.
#[derive(Debug, Clone)]
pub(super) struct Known {
    /// The newest line it knows; 0 before the first.
    pub(super) number: u64,
    /// The digest of that line.
    pub(super) digest: String,
    /// Whether a journal is kept.
    pub(super) kept: bool,
    /// When one that was kept no longer was.
    pub(super) stopped_at: Option<jiff::Timestamp>,
    /// The lines of the acts it owes.
    pub(super) owed: BTreeSet<u64>,
    /// The acts that have no line.
    pub(super) waiting: BTreeSet<Uuid>,
}

/// Reads what the store says, under a lock that lets no line be written until the
/// transaction `tx` ends.
pub(super) async fn known(tx: &mut PgConnection) -> Result<Known, sqlx::Error> {
    sqlx::query("SELECT number FROM withdrawal_head FOR SHARE")
        .execute(&mut *tx)
        .await?;
    // A statement of its own: it sees what whoever held the lock has committed.
    let row = sqlx::query(
        "SELECT h.number, h.digest, h.kept, h.stopped_at, \
                ARRAY(SELECT number FROM withdrawal WHERE owed) AS owed, \
                ARRAY(SELECT id FROM withdrawal WHERE number IS NULL) AS waiting \
           FROM withdrawal_head h",
    )
    .fetch_one(tx)
    .await?;
    Ok(Known {
        number: row.try_get::<i64, _>("number")?.unsigned_abs(),
        digest: row.try_get("digest")?,
        kept: row.try_get("kept")?,
        stopped_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("stopped_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
        owed: row
            .try_get::<Vec<i64>, _>("owed")?
            .into_iter()
            .map(i64::unsigned_abs)
            .collect(),
        waiting: row
            .try_get::<Vec<Uuid>, _>("waiting")?
            .into_iter()
            .collect(),
    })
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
        "ehr_status" => {
            let flags: Option<(bool, bool)> =
                sqlx::query_as("SELECT is_queryable, is_modifiable FROM ehr WHERE id = $1")
                    .bind(act.ehr_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            let Some((is_queryable, is_modifiable)) = flags else {
                return Ok(None);
            };
            let status = sqlx::query(
                "SELECT v.body FROM vo_head h \
                   JOIN version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
                  WHERE h.ehr_id = $1 AND h.kind = 'EHR_STATUS'",
            )
            .bind(act.ehr_id)
            .fetch_optional(tx)
            .await?;
            let subject = match status {
                None => None,
                Some(row) => body_of(&row, "body")?
                    .map(|text| Part::of(&text).map(|status| status.attribute("subject")))
                    .transpose()?
                    .flatten(),
            };
            Ok(Some(State::EhrStatus {
                is_queryable,
                is_modifiable,
                subject,
            }))
        }
        "access_settings" | "party_changed" | "party_inactive" => {
            version_state(tx, act.object_id).await
        }
        _ => Ok(None),
    }
}

/// The kind, the lifecycle state and the content of the latest version of `object`.
/// Of a party its names and contacts stay out: no access hangs on them (RM
/// demographic master02 §Party Identification), and the journal names nobody.
async fn version_state(
    tx: &mut PgConnection,
    object: Option<Uuid>,
) -> Result<Option<State>, StorageError> {
    let row = sqlx::query(
        "SELECT v.kind, v.lifecycle_state, v.body \
           FROM vo_head h \
           JOIN version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
          WHERE h.vo_id = $1",
    )
    .bind(object)
    .fetch_optional(tx)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let class: String = row.try_get("kind")?;
    let content = body_of(&row, "body")?
        .map(|text| Part::of(&text)?.without(left_out(&class)))
        .transpose()?;
    Ok(Some(State::Version {
        class,
        lifecycle_state: row.try_get("lifecycle_state")?,
        content,
    }))
}

/// The attributes of an object of `class` the journal leaves out. The `name` of a
/// `PERSON` should say what kind of party it is, and often is the person's name; that
/// of a relationship is its kind, on which an access can hang.
pub(crate) fn left_out(class: &str) -> &'static [&'static str] {
    match class {
        "PERSON" => &["name", "identities", "contacts"],
        _ => &["identities", "contacts"],
    }
}

/// The attributes of a stored canonical object, each as its text.
struct Part(std::collections::BTreeMap<String, Box<serde_json::value::RawValue>>);

impl Part {
    fn of(text: &str) -> Result<Self, StorageError> {
        serde_json::from_str(text)
            .map(Self)
            .map_err(StorageError::BodyDecode)
    }

    fn attribute(&self, name: &str) -> Option<String> {
        self.0.get(name).map(|value| value.get().to_owned())
    }

    fn without(mut self, names: &[&str]) -> Result<String, StorageError> {
        self.0.retain(|name, _| !names.contains(&name.as_str()));
        serde_json::to_string(&self.0).map_err(StorageError::BodyDecode)
    }
}
