// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The intake a guarded write's statement carries beside its CONTRIBUTION.
//!
//! Where the audit store shares the clinical database, the statement writes
//! the access-log entries in place of a reservation (#7557): one statement,
//! and one commit, writes the version and its record or neither. No
//! specification governs it: our own design.

use std::collections::BTreeSet;

use sqlx::PgConnection;

use super::{GroupWriter, IntakeEntry, PLAIN, PLAIN_18, columns_of, tokens};
use crate::access_log::store::AccessLogError;
use crate::db::server_version::FindOrStore;
use crate::storage::sql_text::SqlText;

/// The select item of a guarded statement's last row that answers, as JSON,
/// each token unit [`BESIDE`] resolved, its ids and the generation they were
/// read in, as [`PLAIN`]'s rows answer them.
pub const INTAKE_RESOLVED: &str = ", (SELECT json_agg(json_build_array(t.record, t.tokens, \
     (SELECT tg.generation FROM tg)) ORDER BY t.record) FROM tok t) AS intake_resolved";

/// The condition that holds the entries of a guarded write to the
/// CONTRIBUTION its statement writes (#7557).
macro_rules! beside_gate {
    () => {
        " WHERE EXISTS (SELECT FROM c)"
    };
}

/// The intake CTEs a guarded write's statement carries in place of a
/// reservation, on `PostgreSQL` 19 (#7557).
///
/// They are [`PLAIN`]'s, with nothing held (`$4` binds no reservation) and
/// the entries and tokens written only when the statement writes its
/// CONTRIBUTION `c`, so one statement, and one commit, writes the version and
/// its record or neither.
pub const BESIDE: &str = intake_ctes!(tokens_19!(), beside_gate!());

/// [`BESIDE`] on `PostgreSQL` 18 ([`PLAIN_18`]).
pub const BESIDE_18: &str = intake_ctes!(tokens_18!(), beside_gate!());

/// One token unit an intake statement resolved: its position, its ids and
/// the generation they were read in.
type Answered = (i32, Vec<i32>, Option<i64>);

/// The values of the intake CTEs a guarded write's statement carries
/// ([`BESIDE`], #7557), owned, so the write's guard holds them until its
/// statement runs.
#[derive(Debug)]
pub struct BesideIntake {
    units: Vec<tokens::Unit>,
    resolved: std::sync::Mutex<Vec<Answered>>,
    texts: Vec<Option<String>>,
    outcomes: Vec<Option<i16>>,
    bytes: Vec<Option<Vec<u8>>>,
    keys: Vec<Vec<u8>>,
    parts: Vec<String>,
    tokens: Vec<Option<String>>,
    generation: Option<i64>,
}

impl BesideIntake {
    /// The placeholders [`BESIDE`] reads, `$1` to `$8`.
    pub const PARAMS: usize = 8;

    /// The values that write `entries`, leaving out the parts `stored` names
    /// and naming the token ids `known` holds, as [`super::take_in`] sends them.
    ///
    /// # Errors
    /// [`AccessLogError::TooMany`] when the batch holds more entries or units
    /// than an `integer` counts.
    pub fn of(
        entries: &[IntakeEntry],
        stored: &BTreeSet<&str>,
        known: &tokens::KnownTokens,
    ) -> Result<Self, AccessLogError> {
        let mut batch = known.batch(entries)?;
        let known_ids = std::mem::take(&mut batch.known);
        let (columns, keys, parts) = columns_of(entries, &known_ids, stored);
        let (tokens, generation, units) = batch.values();
        Ok(Self {
            units,
            resolved: std::sync::Mutex::default(),
            texts: columns
                .texts
                .into_iter()
                .map(|text| text.map(str::to_owned))
                .collect(),
            outcomes: columns.outcomes,
            bytes: columns.bytes,
            keys: keys.into_iter().map(<[u8]>::to_vec).collect(),
            parts: parts.into_iter().map(str::to_owned).collect(),
            tokens,
            generation,
        })
    }

    /// The column of a guarded statement's last row that answers the ids its
    /// token units resolved to ([`INTAKE_RESOLVED`]).
    pub const RESOLVED: &'static str = "intake_resolved";

    /// Keeps the ids the statement answered in `row`'s [`Self::RESOLVED`],
    /// learned once the statement's transaction committed ([`GroupWriter::stored`]).
    ///
    /// # Errors
    /// [`sqlx::Error`] when the column does not decode.
    pub fn read(&self, row: &sqlx::postgres::PgRow) -> Result<(), sqlx::Error> {
        use sqlx::Row as _;
        let answered: Option<sqlx::types::Json<Vec<Answered>>> = row.try_get(Self::RESOLVED)?;
        if let Some(sqlx::types::Json(answered)) = answered {
            *self
                .resolved
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = answered;
        }
        Ok(())
    }

    /// Teaches `known` the ids the committed statement answered.
    pub(super) fn teach(&self, known: &tokens::KnownTokens) {
        let resolved = std::mem::take(
            &mut *self
                .resolved
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        known.learn(&self.units, &resolved);
    }

    /// Binds the values to `query` in placeholder order, with no
    /// reservation (`$4`).
    pub fn bind<'q>(
        &'q self,
        query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
        query
            .bind(&self.texts)
            .bind(&self.outcomes)
            .bind(&self.bytes)
            .bind(None::<uuid::Uuid>)
            .bind(&self.keys)
            .bind(&self.parts)
            .bind(&self.tokens)
            .bind(self.generation)
    }
}

impl BesideIntake {
    /// Writes the entries on `conn` in the intake statement alone ([`PLAIN`]),
    /// for a write that commits no statement of its own to carry them (an
    /// identical re-send); on a connection outside a transaction it commits on
    /// its own.
    ///
    /// # Errors
    /// The database error of the statement.
    pub async fn write_alone(&self, conn: &mut PgConnection) -> Result<(), sqlx::Error> {
        let statement = match FindOrStore::of(conn) {
            FindOrStore::DoSelect => PLAIN,
            FindOrStore::InsertThenRead => PLAIN_18,
        };
        self.bind(sqlx::query(statement))
            .execute(conn)
            .await
            .map(drop)
    }
}

/// Whether the database refused `error`, a statement carrying [`BESIDE`], for
/// a part or token the store does not hold.
///
/// `audit.access_log_intake_unknown` raises SQLSTATE `23503` with no
/// constraint for a shared part, render policy or token generation; the
/// writers forget what they learned and the write sends it again as text.
#[must_use]
pub fn refused_stale(error: &sqlx::Error) -> bool {
    let sqlx::Error::Database(db) = error else {
        return false;
    };
    db.code().as_deref() == Some("23503") && db.constraint().is_none()
}

/// Writes the intake CTEs of `form`'s server ([`BESIDE`] or [`BESIDE_18`])
/// into `sql`, their placeholders the leading ones from `first`
/// ([`SqlText::leading`]).
pub(crate) fn beside_ctes(sql: &mut SqlText, first: usize, form: FindOrStore) {
    let mut rest = match form {
        FindOrStore::DoSelect => BESIDE,
        FindOrStore::InsertThenRead => BESIDE_18,
    };
    while let Some(at) = rest.find('$') {
        let (piece, tail) = rest.split_at(at);
        let digits = tail.get(1..).map_or(0, |after| {
            after.chars().take_while(char::is_ascii_digit).count()
        });
        let number = tail
            .get(1..=digits)
            .and_then(|text| text.parse::<usize>().ok());
        sql.push(piece);
        if let Some(number) = number {
            sql.leading(first.saturating_add(number).saturating_sub(1));
            rest = tail.get(digits.saturating_add(1)..).unwrap_or_default();
        } else {
            sql.push("$");
            rest = tail.get(1..).unwrap_or_default();
        }
    }
    sql.push(rest);
}

impl GroupWriter {
    /// The values of the intake CTEs a guarded write's statement carries for
    /// `entries` ([`BESIDE`]), leaving out the parts and naming the token ids
    /// the writers learned.
    ///
    /// # Errors
    /// As [`BesideIntake::of`].
    pub fn beside(&self, entries: &[IntakeEntry]) -> Result<BesideIntake, AccessLogError> {
        let today = jiff::Timestamp::now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let stored = self.known.parts.stored(entries, today);
        BesideIntake::of(entries, &stored, &self.known.tokens)
    }

    /// Forget every part and token id the writers learned, after a
    /// statement carrying [`BESIDE`] was refused for one the store no longer
    /// holds ([`refused_stale`]).
    pub fn forget(&self) {
        self.known.parts.forget_all();
        self.known.tokens.forget();
    }

    /// Teach the writers what a committed statement carrying `beside` stored
    /// for `entries`: the parts, and the token ids it answered.
    pub fn stored(&self, entries: &[IntakeEntry], beside: &BesideIntake) {
        self.known.parts.learn(entries);
        beside.teach(&self.known.tokens);
    }
}
