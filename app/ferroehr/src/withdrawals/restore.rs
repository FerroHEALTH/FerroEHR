// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restored store and its journal: what is owed, and a journal that begins or ends.
//!
//! Both are a person's word. No openEHR spec governs a restore: our own design (#8361).

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::access::{EMPTY, POLICY, Sealed, State};
use super::journal::{Journal, Line};
use super::store::{CopyError, Standing, Store, known, locked, signed};
use crate::db::acquire::acquire;
use crate::storage::error::StorageError;

/// Notes that the empty line waits to be written. One that waits already keeps its name,
/// since a crash may have left its line.
const EMPTY_WAITS: &str = "INSERT INTO withdrawal AS w (object_id) VALUES ($1) \
     ON CONFLICT (object_id) DO UPDATE SET waits = true, \
         noted_at = CASE WHEN w.waits THEN w.noted_at ELSE now() END, \
         id = CASE WHEN w.waits THEN w.id ELSE gen_random_uuid() END";

/// The newest line of an object, which a restored store may not hold to.
#[derive(Debug, Clone)]
pub struct Owed {
    /// What names the line's act.
    pub id: Uuid,
    /// When the line was written.
    pub at: jiff::Timestamp,
    /// What it says.
    pub sealed: Sealed,
    /// Whether the store holds an act on the same object that the journal does not
    /// know: one that was done since the restore, or one the backup caught before it
    /// was copied. No number tells the two apart, so a person does. It is also set for
    /// all but an erasure where [`Pending::unnoted`] says that nobody can know.
    pub changed: bool,
    number: u64,
}

/// What a store owes to its journal.
#[derive(Debug)]
pub struct Pending {
    /// The newest line the store knows.
    pub store: u64,
    /// The newest line of the journal.
    pub journal: u64,
    /// The journal begins after the store ends: nobody can say from it what was
    /// withdrawn before this instant.
    pub silent_until: Option<jiff::Timestamp>,
    /// When the newest line was written: of anything later the journal says nothing.
    pub until: Option<jiff::Timestamp>,
    /// The keeping of the journal was ended in this store, so no act done in it since
    /// left a note.
    pub unnoted: bool,
    /// The newest line of each object, oldest first, but for the erased EHRs a document had
    /// moved on from: those come before the others.
    pub acts: Vec<Owed>,
    /// The lines past the store's newest.
    ahead: Vec<Line>,
}

impl Store {
    /// The name of the store.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.journal.store()
    }

    /// The pool of the store.
    #[must_use]
    pub fn pool(&self) -> &sqlx::PgPool {
        &self.pool
    }

    /// The directory of its journal.
    #[must_use]
    pub fn dir(&self) -> &std::path::Path {
        self.journal.dir()
    }

    /// `standing` as an operator reads it, after the directory it is about.
    #[must_use]
    pub fn told(&self, standing: Standing) -> String {
        format!("{}: {standing}", self.dir().display())
    }

    /// What the store owes to its journal, which is checked line by line.
    /// Nothing is changed.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the journal ends before the store or is
    /// another one, [`CopyError::Journal`] when a line is damaged or the key is
    /// another one, and a failure of the store.
    pub async fn pending(&self) -> Result<Pending, CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let known = known(&mut tx).await?;
        let restored = match self.compared(&known).await? {
            Standing::Even => false,
            Standing::Restored { .. } => true,
            apart => return Err(CopyError::Apart(apart)),
        };
        // A replay leaves notes of its own on what it does. The row of an act it found
        // changed is owed and waits: `take_over` gave it the name of the line, so the
        // name says nothing there.
        let changed: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT object_id, CASE WHEN owed THEN gen_random_uuid() ELSE id END \
               FROM withdrawal WHERE waits \
             UNION ALL \
             SELECT n.object_id, gen_random_uuid() FROM withdrawal_note n \
              WHERE NOT EXISTS (SELECT 1 FROM withdrawal w \
                                 WHERE w.object_id = n.object_id AND w.owed)",
        )
        .fetch_all(&mut *tx)
        .await?;
        // The lock is held to the end, so no other process writes or removes a line meanwhile.
        let read = self.on_disk(move |journal| {
            let number = known.number;
            let unnoted = !known.kept && number > 0;
            let first = journal.numbers()?.first().copied().unwrap_or(1);
            let from = known.owed.first().copied().unwrap_or(number).min(number);
            let lines = journal.read(from.max(first))?;
            let ids: BTreeSet<Uuid> = lines.iter().map(|line| line.open.id).collect();
            let changed: BTreeSet<Uuid> = changed
                .into_iter()
                .filter_map(|(object, id)| (!ids.contains(&id)).then_some(object))
                .collect();
            let mut newest: BTreeMap<Uuid, &Line> = BTreeMap::new();
            for line in &lines {
                if let Some(sealed) = &line.sealed {
                    newest.insert(sealed.object, line);
                }
            }
            let mut acts: Vec<Owed> = newest
                .into_iter()
                .filter(|(object, line)| {
                    let n = line.open.number;
                    let ahead = n > number && !known.waiting.contains(&line.open.id);
                    *object != EMPTY && (ahead || known.owed.contains(&n))
                })
                .filter_map(|(object, line)| {
                    let sealed = line.sealed.clone()?;
                    Some(Owed {
                        id: line.open.id,
                        at: line.open.at,
                        changed: changed.contains(&object)
                            || (unnoted
                                && !sealed.state.is_erased()
                                && sealed.state != State::DocumentErased),
                        sealed,
                        number: line.open.number,
                    })
                })
                .collect();
            // A document that goes to its record first is there for what the line of that
            // record says of it.
            acts.sort_by_key(|act| (act.sealed.state.moved_on().is_empty(), act.number));
            let begins = lines.first().map(|line| line.open.at);
            Ok(Pending {
                store: number,
                journal: lines.last().map_or(number, |line| line.open.number),
                silent_until: begins
                    .filter(|_| restored && (number == 0 || first > number.saturating_add(1))),
                until: lines.last().map(|line| line.open.at),
                unnoted,
                acts,
                ahead: lines
                    .into_iter()
                    .filter(|line| line.open.number > number)
                    .collect(),
            })
        });
        let read = read.await;
        drop(tx);
        read
    }

    /// Notes in the store the lines of `pending` it does not know, the newest of each
    /// object as owed, and moves its newest line to that of the journal: all of it or
    /// nothing.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the store moved on since `pending` was read,
    /// and a failure of the store.
    pub async fn take_over(&self, pending: &Pending) -> Result<(), CopyError> {
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let known: i64 = sqlx::query_scalar("SELECT number FROM withdrawal_head FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
        if known != signed(pending.store) {
            return Err(CopyError::Apart(Standing::Restored {
                store: known.unsigned_abs(),
                journal: pending.journal,
            }));
        }
        // A line whose commit a crash cut off belongs to the row that waits for it.
        let (ids, numbers): (Vec<Uuid>, Vec<i64>) = pending
            .ahead
            .iter()
            .map(|line| (line.open.id, signed(line.open.number)))
            .unzip();
        sqlx::query(
            "UPDATE withdrawal w SET number = l.number, waits = false \
               FROM unnest($1::uuid[], $2::bigint[]) AS l (id, number) WHERE w.id = l.id",
        )
        .bind(ids)
        .bind(numbers)
        .execute(&mut *tx)
        .await?;
        for act in &pending.acts {
            sqlx::query(
                "INSERT INTO withdrawal (object_id, id, number, waits, owed) \
                 VALUES ($1, $2, $3, $4, true) \
                 ON CONFLICT (object_id) DO UPDATE SET id = excluded.id, \
                     number = excluded.number, waits = excluded.waits, owed = true",
            )
            .bind(act.sealed.object)
            .bind(act.id)
            .bind(signed(act.number))
            .bind(act.changed)
            .execute(&mut *tx)
            .await?;
        }
        if self.clinical() {
            // What a person decided after an earlier restore says nothing of this one.
            let owed: Vec<Uuid> = pending.acts.iter().map(|act| act.sealed.object).collect();
            sqlx::query("UPDATE withdrawal SET held = false WHERE object_id = ANY($1) AND held")
                .bind(owed)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(newest) = pending.ahead.last() {
            sqlx::query(
                "UPDATE withdrawal_head SET number = $1, digest = $2, refusing = false, \
                 kept = true",
            )
            .bind(signed(newest.open.number))
            .bind(&newest.digest)
            .execute(&mut *tx)
            .await?;
        }
        // NOTE: our own design (#5762), which lines the store knows; each act is recorded
        // where it is done again.
        tx.commit().await?;
        Ok(())
    }

    /// Holds each erased document in its register that an earlier release wrote a line for and
    /// that no record of the store names any more (#8829). Returns how many it held.
    ///
    /// Such an object is no EHR, no erased one and no document here. The line alone says what
    /// it was, so it is read; one of an EHR that a restore did not bring back is left alone.
    ///
    /// # Errors
    /// A line does not read, and a failure of the store.
    pub async fn register_documents(&self) -> Result<u64, CopyError> {
        if !self.clinical() {
            return Ok(0);
        }
        let unknown: Vec<i64> = sqlx::query_scalar(
            "SELECT w.number FROM withdrawal w \
              WHERE w.number IS NOT NULL AND NOT w.waits AND NOT w.owed \
                AND w.object_id NOT IN ($1, $2) \
                AND NOT EXISTS (SELECT 1 FROM ehr e WHERE e.id = w.object_id) \
                AND NOT EXISTS (SELECT 1 FROM ehr_deletion d WHERE d.ehr_id = w.object_id) \
                AND NOT EXISTS (SELECT 1 FROM document_deletion d WHERE d.vo_id = w.object_id) \
              ORDER BY w.number",
        )
        .bind(POLICY)
        .bind(EMPTY)
        .fetch_all(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
        .await?;
        if unknown.is_empty() {
            return Ok(0);
        }
        let lines = self
            .on_disk(move |journal| {
                let mut lines = Vec::new();
                for number in unknown.into_iter().map(i64::unsigned_abs) {
                    let open = journal.open_part(number)?;
                    if let (Some((open, _)), Some(sealed)) = (open, journal.sealed_part(number)?) {
                        lines.push((open.at, sealed));
                    }
                }
                Ok(lines)
            })
            .await?;
        let mut held = 0_u64;
        for (at, sealed) in lines {
            if sealed.state == State::DocumentErased {
                self.register_erased(&sealed, at).await?;
                held = held.saturating_add(1);
            }
        }
        Ok(held)
    }

    /// Holds the object of `line`, which says that it was erased, in the register of its
    /// kind, with the time of that line: an import, a load and the identity feed ask it
    /// (#8721, #8696, #8829).
    ///
    /// # Errors
    /// The statement fails.
    pub async fn register_erased(
        &self,
        line: &Sealed,
        at: jiff::Timestamp,
    ) -> Result<(), CopyError> {
        let object = line.object;
        let sql = if line.state == State::DocumentErased {
            "INSERT INTO document_deletion (vo_id, deleted_at) VALUES ($1, $2) \
             ON CONFLICT (vo_id) DO UPDATE SET deleted_at = EXCLUDED.deleted_at"
        } else if self.clinical() {
            "INSERT INTO ehr_deletion (ehr_id, deleted_at, journaled) VALUES ($1, $2, true) \
             ON CONFLICT (ehr_id) DO UPDATE SET deleted_at = EXCLUDED.deleted_at"
        } else {
            "INSERT INTO party_deletion (vo_id, deleted_at) VALUES ($1, $2) \
             ON CONFLICT (vo_id) DO UPDATE SET deleted_at = EXCLUDED.deleted_at"
        };
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        sqlx::query(sql)
            .bind(object)
            .bind(jiff_sqlx::Timestamp::from(at))
            .execute(&mut *conn)
            .await?;
        if !self.clinical() {
            // A patient the feed knew without a PERSON when the backup was made.
            sqlx::query(
                "UPDATE pmir_identity SET erased_at = $2 WHERE person_id IS NULL \
                    AND erased_at IS NULL AND pmir_identity_digest(pix_id) = $1",
            )
            .bind(object)
            .bind(jiff_sqlx::Timestamp::from(at))
            .execute(&mut *conn)
            .await?;
        }
        Ok(())
    }

    /// Notes that the line of the act `id` is no longer owed: it is in force, or a
    /// person closed it. Returns whether it was owed.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn settle(&self, id: Uuid) -> Result<bool, CopyError> {
        let settled = sqlx::query("UPDATE withdrawal SET owed = false WHERE id = $1 AND owed")
            .bind(id)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(settled.rows_affected() > 0)
    }

    /// Notes that the owed act `id` is an erased EHR that is held under a restriction until
    /// a person decided ([`Standing::Held`]).
    ///
    /// # Errors
    /// The statement fails.
    pub async fn hold(&self, id: Uuid) -> Result<(), CopyError> {
        // NOTE: our own design (#5762), the restriction itself is recorded where it is set.
        sqlx::query("UPDATE withdrawal SET held = true WHERE id = $1 AND owed")
            .bind(id)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }

    /// Notes that nothing is left to do on the erased EHR of the act `id`, which was held.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn let_go(&self, id: Uuid) -> Result<(), CopyError> {
        if !self.clinical() {
            return Ok(());
        }
        // NOTE: our own design (#5762), the operator who closes the act is recorded there.
        sqlx::query("UPDATE withdrawal SET held = false WHERE id = $1 AND held")
            .bind(id)
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }

    /// The acts the store owes, off its own table: it needs no journal that reads.
    /// Each is its name and the EHR or the party it was about.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn owing(&self) -> Result<Vec<(Uuid, Uuid)>, CopyError> {
        let owed = "SELECT id, object_id FROM withdrawal WHERE owed ORDER BY number";
        Ok(sqlx::query_as(owed)
            .fetch_all(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?)
    }

    /// Reads every line of the journal and opens each, and returns when the newest
    /// was written.
    ///
    /// It holds up no copy, so another process may write or remove a line meanwhile. What
    /// does not hold is read once more under the lock before it is called damage.
    ///
    /// # Errors
    /// [`CopyError::Journal`] names the first line that does not hold.
    pub async fn verify(&self) -> Result<Option<jiff::Timestamp>, CopyError> {
        match self.whole().await {
            Err(CopyError::Journal(_)) => {}
            read => return read,
        }
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        locked(&mut tx).await?;
        let read = self.whole().await;
        drop(tx);
        read
    }

    /// Every line of the journal, read as [`Self::verify`] says.
    async fn whole(&self) -> Result<Option<jiff::Timestamp>, CopyError> {
        self.on_disk(|journal| {
            let first = journal.numbers()?.first().copied().unwrap_or(1);
            Ok(journal.read(first)?.last().map(|line| line.open.at))
        })
        .await
    }

    /// From when on the journal of this store says nothing, as far as `standing`
    /// tells, when a journal may be begun anew there.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the store stands even, was restored or owes an act.
    pub fn silent_from(standing: Standing) -> Result<Option<jiff::Timestamp>, CopyError> {
        match standing {
            Standing::JournalBehind { until, .. } => Ok(until),
            Standing::NotBegun => Ok(None),
            apart => Err(CopyError::Apart(apart)),
        }
    }

    /// Begins the journal in an empty directory, where none was kept or after the old
    /// one was lost or damaged: what every object the store still names gives access to
    /// is written again.
    ///
    /// The first line leaves a number out after the store's newest, so every backup of
    /// before is seen to have a gap, and its replay names what the journal cannot say.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the store stands even, was restored or owes an
    /// act; [`CopyError::Full`] when the directory holds a line; a failure of
    /// the store or the directory.
    pub async fn begin_anew(&self) -> Result<u64, CopyError> {
        Self::silent_from(self.standing().await?)?;
        if !self.on_disk(Journal::numbers).await?.is_empty() {
            return Err(CopyError::Full(self.dir().to_owned()));
        }
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        sqlx::query(
            "UPDATE withdrawal_head SET kept = true, \
                    number = CASE WHEN number > 0 THEN number + 1 ELSE 0 END",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE withdrawal SET number = NULL, waits = true, \
                    noted_at = CASE WHEN waits THEN noted_at ELSE now() END",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(EMPTY_WAITS)
            .bind(EMPTY)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), a journal that begins is no request's act.
        tx.commit().await?;
        drop(conn);
        let first = self.copy_batch(true).await?;
        Ok(first.saturating_add(self.copy().await?))
    }

    /// Removes the lines written before `before` and the rows of them, up to the
    /// first younger one. The line the store names stays, so when it is too old an
    /// empty one is written after it first.
    ///
    /// # Errors
    /// The store or the directory fails.
    pub async fn forget(&self, before: jiff::Timestamp) -> Result<(), CopyError> {
        let mut newest = self.newest().await?;
        let held = self
            .on_disk(move |journal| {
                Ok(match journal.open_part(newest)? {
                    Some((open, _)) if open.at < before => journal.sealed_part(newest)?,
                    _ => None,
                })
            })
            .await?;
        if held.is_some_and(|sealed| sealed.object != EMPTY) {
            sqlx::query(EMPTY_WAITS)
                .bind(EMPTY)
                .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
                .await?;
            self.copy().await?;
            newest = self.newest().await?;
        }
        let first = self
            .on_disk(move |journal| {
                for number in journal.numbers()?.range(..newest) {
                    if let Some((open, _)) = journal.open_part(*number)?
                        && open.at >= before
                    {
                        return Ok(*number);
                    }
                }
                Ok(newest)
            })
            .await?;
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        // Nobody reads the journal under this lock while its lines go.
        locked(&mut tx).await?;
        self.on_disk(move |journal| journal.forget_before(first))
            .await?;
        sqlx::query("DELETE FROM withdrawal WHERE number < $1 AND NOT owed AND NOT waits")
            .bind(signed(first))
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), the numbers of lines no backup needs.
        tx.commit().await?;
        Ok(())
    }

    /// The newest line the store knows.
    async fn newest(&self) -> Result<u64, CopyError> {
        let newest: i64 = sqlx::query_scalar("SELECT number FROM withdrawal_head")
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(newest.unsigned_abs())
    }
}

/// How many lines the store behind `pool` owes to its journal; `None` when it keeps none.
/// The database says so itself, so a server that was given no `[recovery]` finds out.
///
/// # Errors
/// The statement fails.
pub async fn keeps(pool: &sqlx::PgPool) -> Result<Option<i64>, StorageError> {
    let owed = "SELECT (SELECT count(*) FROM withdrawal WHERE owed) FROM withdrawal_head h \
         WHERE h.kept";
    Ok(sqlx::query_scalar(owed)
        .fetch_optional(&mut *acquire(pool).await?)
        .await?)
}

/// Ends the keeping of a journal in the store behind `pool`.
///
/// No act is refused for one
/// or leaves a note, and what was noted goes (GDPR Art. 5(1)(e)). The store still names
/// its newest line, so a journal that goes on after it can be replayed. Returns whether
/// it ended: not in a store that keeps none or that owes a line, which is not in force.
///
/// # Errors
/// A statement fails.
pub async fn stop(pool: &sqlx::PgPool, clinical: bool) -> Result<bool, StorageError> {
    let mut conn = acquire(pool).await?;
    let mut tx = sqlx::Connection::begin(&mut *conn).await?;
    let stopped = sqlx::query(
        "UPDATE withdrawal_head SET kept = false, refusing = false \
          WHERE kept AND NOT EXISTS (SELECT 1 FROM withdrawal WHERE owed)",
    )
    .execute(&mut *tx)
    .await?;
    if stopped.rows_affected() == 0 {
        return Ok(false);
    }
    if clinical {
        sqlx::query("UPDATE ehr_deletion SET journaled = true WHERE NOT journaled")
            .execute(&mut *tx)
            .await?;
    }
    for statement in ["DELETE FROM withdrawal_note", "DELETE FROM withdrawal"] {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    // NOTE: our own design (#5762), a journal that ends is no request's act.
    tx.commit().await?;
    Ok(true)
}
