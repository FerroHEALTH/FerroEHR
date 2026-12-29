// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restored store and its journal: which acts it owes, that it took them
//! over, and a journal that is begun anew after the old one was lost. No
//! openEHR spec governs a restore: our own design (#8361).

use std::collections::BTreeSet;

use uuid::Uuid;

use super::journal::{Journal, Line, Sealed};
use super::store::{CopyError, Standing, Store};
use crate::db::acquire::acquire;
use crate::storage::error::StorageError;

/// The kind of the line a journal begins with, which withdraws nothing.
const START: &str = "start";

/// An act of the journal that a restored store may not hold.
#[derive(Debug, Clone)]
pub struct Owed {
    /// What names the act.
    pub id: Uuid,
    /// When it was done.
    pub at: jiff::Timestamp,
    /// What it was about.
    pub sealed: Sealed,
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
    /// The newest act on each object, oldest first.
    pub acts: Vec<Owed>,
    /// The lines past the store's newest.
    ahead: Vec<Line>,
    /// The lines a later one took the place of.
    replaced: BTreeSet<u64>,
}

fn signed(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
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
        let (number, digest, owed, waiting): (i64, String, Vec<i64>, Vec<Uuid>) = sqlx::query_as(
            "SELECT number, digest, \
                    ARRAY(SELECT number FROM withdrawal WHERE owed), \
                    ARRAY(SELECT id FROM withdrawal WHERE number IS NULL) \
               FROM withdrawal_head",
        )
        .fetch_one(&mut *conn)
        .await?;
        drop(conn);
        let number = number.unsigned_abs();
        let owed: BTreeSet<u64> = owed.into_iter().map(i64::unsigned_abs).collect();
        let waiting: BTreeSet<Uuid> = waiting.into_iter().collect();
        let restored = match self.compared(number, digest, waiting.clone()).await? {
            Standing::Even => false,
            Standing::Restored { .. } => true,
            apart => return Err(CopyError::Apart(apart)),
        };
        self.on_disk(move |journal| {
            let first = journal.numbers()?.first().copied().unwrap_or(1);
            let from = owed.first().copied().unwrap_or(number).min(number);
            let lines = journal.read(from.max(first))?;
            let replaced: BTreeSet<u64> = lines
                .iter()
                .flat_map(|line| line.open.replaces.iter().copied())
                .collect();
            let acts = lines
                .iter()
                .filter(|line| {
                    let n = line.open.number;
                    let ahead = n > number && !waiting.contains(&line.open.id);
                    (ahead || owed.contains(&n)) && !replaced.contains(&n)
                })
                .filter_map(|line| {
                    let sealed = line.sealed.clone().filter(|sealed| sealed.kind != START)?;
                    Some(Owed {
                        id: line.open.id,
                        at: line.open.at,
                        sealed,
                    })
                })
                .collect();
            let begins = lines.first().map(|line| line.open.at);
            Ok(Pending {
                store: number,
                journal: lines.last().map_or(number, |line| line.open.number),
                silent_until: begins
                    .filter(|_| restored && (number == 0 || first > number.saturating_add(1))),
                acts,
                ahead: lines
                    .into_iter()
                    .filter(|line| line.open.number > number)
                    .collect(),
                replaced,
            })
        })
        .await
    }

    /// Notes in the store the lines of `pending` it does not know, each act as
    /// owed, and moves its newest line to that of the journal: all of it or
    /// nothing. An act the store holds already keeps its place.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the store moved on since `pending` was read,
    /// and a failure of the store.
    pub async fn take_over(&self, pending: &Pending) -> Result<(), CopyError> {
        let owed: BTreeSet<Uuid> = pending.acts.iter().map(|act| act.id).collect();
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
        for line in &pending.ahead {
            let number = signed(line.open.number);
            if let Some(sealed) = &line.sealed {
                sqlx::query(
                    "INSERT INTO withdrawal (id, made_at, kind, ehr_id, object_id, number, owed) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7) \
                     ON CONFLICT (id) DO UPDATE SET number = excluded.number",
                )
                .bind(line.open.id)
                .bind(jiff_sqlx::Timestamp::from(line.open.at))
                .bind(&sealed.kind)
                .bind(sealed.ehr_id)
                .bind(sealed.object_id)
                .bind(number)
                .bind(owed.contains(&line.open.id))
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query("UPDATE withdrawal SET number = $2 WHERE id = $1")
                    .bind(line.open.id)
                    .bind(number)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let replaced: Vec<i64> = pending.replaced.iter().copied().map(signed).collect();
        sqlx::query("UPDATE withdrawal SET owed = false WHERE owed AND number = ANY($1)")
            .bind(replaced)
            .execute(&mut *tx)
            .await?;
        if let Some(newest) = pending.ahead.last() {
            sqlx::query("UPDATE withdrawal_head SET number = $1, digest = $2, refusing = false")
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

    /// Whether the store holds a younger mark of the kind of `act` on its object:
    /// what was asked for since goes before it, and a mark that was put again has
    /// left one too.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn superseded(&self, act: &Owed) -> Result<bool, CopyError> {
        let Sealed {
            kind,
            ehr_id,
            object_id,
            ..
        } = &act.sealed;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM withdrawal \
              WHERE made_at > $1 AND id <> $2 \
                AND kind = $3 AND ehr_id = $4 AND object_id IS NOT DISTINCT FROM $5)",
        )
        .bind(jiff_sqlx::Timestamp::from(act.at))
        .bind(act.id)
        .bind(kind)
        .bind(ehr_id)
        .bind(object_id)
        .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
        .await?)
    }

    /// Whether the act `id` is owed.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn owes(&self, id: Uuid) -> Result<bool, CopyError> {
        let owed = "SELECT EXISTS (SELECT 1 FROM withdrawal WHERE id = $1 AND owed)";
        Ok(sqlx::query_scalar(owed)
            .bind(id)
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?)
    }

    /// Notes that the act `id` is no longer owed, `closed` for a reason or done.
    /// Returns whether it was owed.
    ///
    /// # Errors
    /// The statement fails.
    pub async fn settle(&self, id: Uuid, closed: Option<&str>) -> Result<bool, CopyError> {
        let settled =
            sqlx::query("UPDATE withdrawal SET owed = false, closed = $2 WHERE id = $1 AND owed")
                .bind(id)
                .bind(closed)
                .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
                .await?;
        Ok(settled.rows_affected() > 0)
    }

    /// Begins the journal anew in an empty directory, after the old one was
    /// lost or damaged: every act the store still holds is written again, from
    /// the number after the store's newest line on.
    ///
    /// A backup of before is then older than the first line, so its replay
    /// names what the journal cannot say.
    ///
    /// # Errors
    /// [`CopyError::Apart`] when the store stands even, was restored or owes an
    /// act; [`CopyError::Full`] when the directory holds a line; a failure of
    /// the store or the directory.
    pub async fn begin_anew(&self) -> Result<u64, CopyError> {
        let standing = self.standing().await?;
        if !matches!(standing, Standing::JournalBehind { .. }) {
            return Err(CopyError::Apart(standing));
        }
        if !self.on_disk(Journal::numbers).await?.is_empty() {
            return Err(CopyError::Full(self.dir().to_owned()));
        }
        let mut conn = acquire(&self.pool).await.map_err(StorageError::from)?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        sqlx::query("SELECT number FROM withdrawal_head FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE withdrawal SET number = NULL WHERE number IS NOT NULL")
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO withdrawal (kind) VALUES ($1)")
            .bind(START)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#5762), a journal that begins is no request's act.
        tx.commit().await?;
        drop(conn);
        let first = self.copy_batch(true).await?;
        Ok(first.saturating_add(self.copy().await?))
    }

    /// Removes the lines done before `before` and the notes of them. The line
    /// the store names stays, and so does everything from the first younger one
    /// on.
    ///
    /// # Errors
    /// The store or the directory fails.
    pub async fn forget(&self, before: jiff::Timestamp) -> Result<(), CopyError> {
        let newest: i64 = sqlx::query_scalar("SELECT number FROM withdrawal_head")
            .fetch_one(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        let newest = newest.unsigned_abs();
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
        self.on_disk(move |journal| journal.forget_before(first))
            .await?;
        sqlx::query("DELETE FROM withdrawal WHERE number < $1 AND NOT owed")
            .bind(signed(first))
            .execute(&mut *acquire(&self.pool).await.map_err(StorageError::from)?)
            .await?;
        Ok(())
    }
}
