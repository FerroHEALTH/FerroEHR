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

use opentelemetry::KeyValue;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use super::access::{EMPTY, Sealed, State};
use super::journal::{Act, Journal, JournalError, Open};
use super::now;
use crate::db::acquire::acquire;
use crate::party_binding::BindingMapping;
use crate::storage::error::StorageError;
use crate::telemetry::metrics::metrics;

/// Takes the notes of a store up in `withdrawal`, once for each object. A row that waits
/// already keeps its name until it has its line, since a crash may have left that line,
/// and one that is owed keeps the line the replay reads: their notes stay.
const TAKE_UP_PARTY: &str = "WITH n AS (DELETE FROM withdrawal_note o \
        WHERE NOT EXISTS (SELECT 1 FROM withdrawal w \
            WHERE w.object_id = o.object_id AND (w.waits OR w.owed)) \
        RETURNING o.object_id, o.noted_at) \
     INSERT INTO withdrawal (object_id, noted_at) \
     SELECT object_id, min(noted_at) FROM n GROUP BY object_id \
     ON CONFLICT (object_id) DO UPDATE SET id = gen_random_uuid(), waits = true, \
        noted_at = EXCLUDED.noted_at";

/// [`TAKE_UP_PARTY`] and the erased EHRs: the row a deletion leaves in `ehr_deletion` is
/// its note.
const TAKE_UP_CLINICAL: &str = "WITH n AS (DELETE FROM withdrawal_note o \
        WHERE NOT EXISTS (SELECT 1 FROM withdrawal w \
            WHERE w.object_id = o.object_id AND (w.waits OR w.owed)) \
        RETURNING o.object_id, o.noted_at), \
     d AS (UPDATE ehr_deletion d SET journaled = true WHERE NOT d.journaled \
        AND NOT EXISTS (SELECT 1 FROM withdrawal w \
            WHERE w.object_id = d.ehr_id AND (w.waits OR w.owed)) \
        RETURNING d.ehr_id, d.deleted_at) \
     INSERT INTO withdrawal (object_id, noted_at) \
     SELECT object_id, min(noted_at) \
       FROM (SELECT object_id, noted_at FROM n UNION ALL SELECT ehr_id, deleted_at FROM d) a \
      GROUP BY object_id \
     ON CONFLICT (object_id) DO UPDATE SET id = gen_random_uuid(), waits = true, \
        noted_at = EXCLUDED.noted_at, \
        held = withdrawal.held AND EXISTS (SELECT 1 FROM ehr e WHERE e.id = EXCLUDED.object_id)";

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
    Cut(#[from] tokio::sync::oneshot::error::RecvError),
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

/// What waits in the party store: the acts that were taken up and the notes that were not.
const WAITS_PARTY: &str = "SELECT count(DISTINCT object_id), min(noted_at) FROM ( \
        SELECT object_id, noted_at FROM withdrawal WHERE waits \
        UNION ALL SELECT object_id, noted_at FROM withdrawal_note) w";

/// [`WAITS_PARTY`] of the clinical store, with the erased EHRs.
const WAITS_CLINICAL: &str = "SELECT count(DISTINCT object_id), min(noted_at) FROM ( \
        SELECT object_id, noted_at FROM withdrawal WHERE waits \
        UNION ALL SELECT object_id, noted_at FROM withdrawal_note \
        UNION ALL SELECT ehr_id, deleted_at FROM ehr_deletion WHERE NOT journaled) w";

/// The acts that are in force and have no line yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Waits {
    /// How many objects they are on.
    pub acts: u64,
    /// When the oldest was noted.
    pub since: Option<jiff::Timestamp>,
}

impl Waits {
    /// These and those of another store.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let since = self.since.into_iter().chain(other.since).min();
        let acts = self.acts.saturating_add(other.acts);
        Self { acts, since }
    }
}

impl std::fmt::Display for Waits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} acts wait for it", self.acts)?;
        self.since
            .map_or(Ok(()), |since| write!(f, ", the oldest since {since}"))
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
    /// No journal of this store is kept, and it holds records: whether it was
    /// restored cannot be told from it.
    NotBegun,
    /// A replay was begun and has not put everything in force again.
    Owed {
        /// The acts that are left.
        acts: u64,
    },
    /// All a replay left are erased EHRs it holds for a person to decide on, each under a
    /// restriction as a whole. The store and the journal agree otherwise (#8711).
    Held {
        /// The EHRs.
        ehrs: u64,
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
                "no journal of withdrawals is kept for this database, which holds records. It is a \
                 server that begins to keep one, or a restored backup of before: nobody \
                 can tell from it, so nothing is served. After a restore ask the audit repository \
                 first what was withdrawn since the backup. Then run `ferroehr recovery accept-gap \
                 --operator NAME`",
            ),
            Self::Owed { acts } => write!(
                f,
                "a replay after a restore left {acts} withdrawals that are not in force, so \
                 nothing is served. Run `ferroehr recovery replay --journal --operator NAME` again and \
                 apply its plan; close what you did by hand with `ferroehr recovery close --journal \
                 --acts FILE --reason REASON --operator NAME`"
            ),
            Self::Held { ehrs } => write!(
                f,
                "a replay after a restore holds {ehrs} erased records under a restriction, \
                 because a document in each is another person's or may be. The server serves the \
                 others, and this command waits. Write the acts to a file with `ferroehr recovery \
                 owed --plan FILE --operator NAME`, close them with `ferroehr recovery close \
                 --journal --acts FILE --reason by-hand-next --operator NAME`, and do what the \
                 book says under \"After a restore\""
            ),
        }
    }
}

/// One store with its journal.
#[derive(Debug, Clone)]
pub struct Store {
    pub(super) pool: PgPool,
    pub(super) journal: Arc<Journal>,
    /// Which identifiers of a party bind whom.
    mapping: Arc<BindingMapping>,
}

/// An object that waits for its line.
struct Waiting {
    object: Uuid,
    id: Uuid,
    /// The line about it that the new one replaces.
    number: Option<i64>,
}

impl Store {
    /// The store behind `pool` with `journal`, whose parties are read by the
    /// `mapping` of the server: a line written under another one would name other
    /// logins.
    #[must_use]
    pub const fn new(pool: PgPool, journal: Arc<Journal>, mapping: Arc<BindingMapping>) -> Self {
        Self {
            pool,
            journal,
            mapping,
        }
    }

    /// Does `work` on the files of the journal ([`Disk::run`](super::disk::Disk::run)).
    pub(super) async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Journal) -> Result<T, JournalError> + Send + 'static,
    ) -> Result<T, CopyError> {
        let journal = Arc::clone(&self.journal);
        let disk = self.journal.disk();
        disk.run(move || work(&journal)).await
    }

    /// Compares the store with its journal, and changes neither.
    ///
    /// # Errors
    /// The store or the directory does not answer, or a line is damaged.
    pub async fn standing(&self) -> Result<Standing, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let known = known(&mut tx).await?;
        let acts = u64::try_from(known.owed.len()).unwrap_or(u64::MAX);
        if acts > 0 && self.held(&mut tx).await? < acts {
            return Ok(Standing::Owed { acts });
        }
        // The lock is held to the end, so no other process writes a line meanwhile.
        let standing = self.compared(&known).await?;
        drop(tx);
        Ok(match standing {
            Standing::Even if acts > 0 => Standing::Held { ehrs: acts },
            standing => standing,
        })
    }

    /// How many owed acts are erased EHRs that wait for a person and are shown to nobody.
    async fn held(&self, tx: &mut PgConnection) -> Result<u64, CopyError> {
        if !self.clinical() {
            return Ok(0);
        }
        let held: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM withdrawal w JOIN ehr e ON e.id = w.object_id \
              WHERE w.owed AND w.held AND e.restricted_at IS NOT NULL",
        )
        .fetch_one(tx)
        .await?;
        Ok(held.unsigned_abs())
    }

    /// How many erased EHRs a replay held for a person and are still here, also once their
    /// act is closed: the work is done when the record is gone.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn still_held(&self) -> Result<u64, CopyError> {
        if !self.clinical() {
            return Ok(0);
        }
        let held: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM withdrawal w JOIN ehr e ON e.id = w.object_id WHERE w.held",
        )
        .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
        .await?;
        Ok(held.unsigned_abs())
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
                ..
            } = known;
            let newest = journal.numbers()?.last().copied().unwrap_or(0);
            if !kept && newest <= number {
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
             INSERT INTO withdrawal (object_id) SELECT $1 FROM h"
        );
        // NOTE: our own design (#5762), the start of a journal is no request's act.
        sqlx::query(sqlx::AssertSqlSafe(begun))
            .bind(EMPTY)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }

    /// Whether the store is the clinical one.
    pub(crate) fn clinical(&self) -> bool {
        self.name() == "clinical"
    }

    /// Whether an act waits to be copied. It reads the store alone, so a server
    /// asks it often.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn waits(&self) -> Result<bool, CopyError> {
        let waits = if self.clinical() {
            // What is noted on an EHR that is held has its line once a person closed it.
            "SELECT EXISTS (SELECT 1 FROM withdrawal_note n WHERE NOT EXISTS ( \
                        SELECT 1 FROM withdrawal w WHERE w.object_id = n.object_id AND w.held \
                           AND w.owed)) \
                 OR EXISTS (SELECT 1 FROM withdrawal WHERE waits AND NOT (held AND owed)) \
                 OR EXISTS (SELECT 1 FROM ehr_deletion WHERE NOT journaled)"
        } else {
            "SELECT EXISTS (SELECT 1 FROM withdrawal_note) \
                 OR EXISTS (SELECT 1 FROM withdrawal WHERE waits)"
        };
        Ok(sqlx::query_scalar(waits)
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?)
    }

    /// What is in force and waits for its line, for an operator: no id. The gauge
    /// `withdrawal_journal_waiting` has it from here.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn behind(&self) -> Result<Waits, CopyError> {
        let waits = if self.clinical() {
            WAITS_CLINICAL
        } else {
            WAITS_PARTY
        };
        let (acts, since): (i64, Option<jiff_sqlx::Timestamp>) = sqlx::query_as(waits)
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        let waits = Waits {
            acts: acts.unsigned_abs(),
            since: since.map(jiff_sqlx::Timestamp::to_jiff),
        };
        let store = [KeyValue::new("store", self.journal.store())];
        metrics()
            .withdrawal_journal_waiting
            .record(waits.acts, &store);
        Ok(waits)
    }

    /// Copies every act that waits to the journal, and returns how many lines that
    /// took.
    ///
    /// # Errors
    /// The store or the journal fails, or the two are not of one history. What
    /// was not copied waits.
    pub async fn copy(&self) -> Result<u64, CopyError> {
        let mut copied = 0_u64;
        loop {
            self.take_up().await?;
            let batch = self.copy_batch(false).await?;
            copied = copied.saturating_add(batch);
            if batch == 0 {
                return Ok(copied);
            }
        }
    }

    /// Gives each object that was noted a row that waits. It is committed on its own,
    /// so an act keeps its name whatever becomes of the copy, and under the lock of the
    /// head, so no copy that is under way takes the row for its own.
    async fn take_up(&self) -> Result<(), CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        locked(&mut tx).await?;
        let statement = if self.clinical() {
            TAKE_UP_CLINICAL
        } else {
            TAKE_UP_PARTY
        };
        sqlx::query(statement).execute(&mut *tx).await?;
        // NOTE: our own design (#5762), the names of acts that are recorded already.
        tx.commit().await?;
        Ok(())
    }

    /// Copies the next acts that wait. A journal that is begun `anew` is empty, and
    /// goes on from the line the store names.
    pub(super) async fn copy_batch(&self, anew: bool) -> Result<u64, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        locked(&mut tx).await?;
        let known = known(&mut tx).await?;
        if known.waiting.is_empty() {
            return Ok(0);
        }
        let standing = self.compared(&known).await?;
        let (mut number, mut digest) = (known.number, known.digest);
        if standing != Standing::Even && !anew {
            return Err(CopyError::Apart(standing));
        }
        let left = self.on_disk(move |journal| journal.names_after(number));
        let waiting = waiting(&mut tx, &left.await?).await?;
        let mut copied = 0_u64;
        for act in waiting {
            number = number.saturating_add(1);
            // What is in force at the copy and not at the act: an object that comes back
            // from the archive is noted too, and a later change has a later line.
            let line = Act {
                id: act.id,
                at: jiff::Timestamp::now(),
                replaces: act.number.map(i64::unsigned_abs),
                sealed: Sealed {
                    object: act.object,
                    state: self.state(&mut tx, act.object, false).await?,
                },
            };
            digest = self
                .on_disk(move |journal| match journal.open_part(number)? {
                    // A crash left the line of this very act.
                    Some((Open { id, .. }, held)) if id == line.id => {
                        journal.replace(number, line.replaces)?;
                        Ok(held)
                    }
                    _ => journal.append(number, &digest, &line),
                })
                .await?;
            sqlx::query("UPDATE withdrawal SET number = $2, waits = false WHERE object_id = $1")
                .bind(act.object)
                .bind(signed(number))
                .execute(&mut *tx)
                .await?;
            copied = copied.saturating_add(1);
        }
        sqlx::query("UPDATE withdrawal_head SET number = $1, digest = $2, refusing = false")
            .bind(signed(number))
            .bind(&digest)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), the numbers of acts that are recorded already.
        tx.commit().await?;
        Ok(copied)
    }

    async fn state(
        &self,
        tx: &mut PgConnection,
        object: Uuid,
        named: bool,
    ) -> Result<State, StorageError> {
        if self.clinical() {
            now::ehr(tx, object, named).await
        } else {
            now::party(tx, object, &self.mapping).await
        }
    }

    /// What `object` gives access to now, with the subject of an EHR.
    ///
    /// # Errors
    /// The store does not answer, or a body does not read.
    pub async fn now(&self, object: Uuid) -> Result<State, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        Ok(self.state(&mut conn, object, true).await?)
    }

    /// Says in the store whether the journal can be written: while `refusing`,
    /// the clinical store refuses a withdrawal before it is committed.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn set_refusing(&self, refusing: bool) -> Result<(), CopyError> {
        let store = [KeyValue::new("store", self.journal.store())];
        metrics()
            .withdrawal_journal_unwritable
            .record(u64::from(refusing), &store);
        sqlx::query("UPDATE withdrawal_head SET refusing = $1 WHERE refusing <> $1")
            .bind(refusing)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }
}

pub(super) fn signed(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// Takes the lock that gives the lines of every server process one order.
pub(super) async fn locked(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT number FROM withdrawal_head FOR UPDATE")
        .execute(tx)
        .await?;
    Ok(())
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
    /// The lines that are not in force yet.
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
        "SELECT h.number, h.digest, h.kept, \
                ARRAY(SELECT number FROM withdrawal WHERE owed) AS owed, \
                ARRAY(SELECT id FROM withdrawal WHERE waits AND NOT owed) AS waiting \
           FROM withdrawal_head h",
    )
    .fetch_one(tx)
    .await?;
    Ok(Known {
        number: row.try_get::<i64, _>("number")?.unsigned_abs(),
        digest: row.try_get("digest")?,
        kept: row.try_get("kept")?,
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

/// The next objects that wait, those first whose lines a copy that was cut off `left`,
/// in the order of these lines: each is taken over at its own number. One that is owed
/// is left: its line is what the replay still has to do, and a new one would take its
/// place.
async fn waiting(tx: &mut PgConnection, left: &[Uuid]) -> Result<Vec<Waiting>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT object_id, id, number FROM withdrawal WHERE waits AND NOT owed \
          ORDER BY array_position($2::uuid[], id), object_id LIMIT $1",
    )
    .bind(BATCH)
    .bind(left)
    .fetch_all(tx)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Waiting {
                object: row.try_get("object_id")?,
                id: row.try_get("id")?,
                number: row.try_get("number")?,
            })
        })
        .collect()
}
