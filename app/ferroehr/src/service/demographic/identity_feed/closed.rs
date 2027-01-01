// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PERSON`s whose numbers open nothing until the Registry was asked (#8881).
//!
//! A refill that writes the patient identifier rows a store had lost closes each `PERSON`
//! it writes them for ([`crate::party_binding::grants::caller::closed`]), because a number
//! the Registry took away meanwhile still stands in the body. A task of its own asks the
//! Registry who has each number (ITI-78, PDQm 3.2.0 §2:3.78.4.1), one `PERSON` at a time.
//! It opens one that is a patient of the Registry when nobody else has a number of theirs,
//! and one the feed ties to nobody when nobody has: a delete received meanwhile left no
//! trace of whose `PERSON` it was. Every other one stays closed, is asked about again and
//! is listed for an operator, who can open it by hand. An EHR id, a care relationship and
//! a record subject find the record all the same. No specification governs this: our own
//! design.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::{Connection as _, PgConnection};
use uuid::Uuid;

use super::apply::{APPLY_LOCK, IDLE};
use super::operator::{OBJECT_CLOSED, REASON_LIMIT, operator};
use super::plan;
use super::read_back::ReadBackError;
use super::subscribe::Subscription;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// The advisory lock key the asking replica holds ("pmif" in ASCII).
const LOCK: i64 = 0x706d_6966;

/// How long nobody is asked about after the Registry did not answer.
const PAUSE: Duration = Duration::from_secs(60);

/// What an operator has to have checked before they open a `PERSON` by hand.
const TO_CHECK: &str = "the Registry must give each number in this PERSON to this patient and to \
     nobody else: compare them there, and take out of the PERSON each number it does not";

/// Why the numbers of a `PERSON` stay closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "kebab-case")]
#[sqlx(type_name = "text", rename_all = "kebab-case")]
pub enum StaysClosed {
    /// The Registry gave no answer that reads.
    NoAnswer,
    /// The Registry gives one of the numbers to somebody else.
    AnotherPatient,
    /// The `PERSON` is a patient of the Registry, which gives one of the numbers to nobody.
    NotThePatient,
}

/// A `PERSON` whose numbers stayed closed after the Registry was asked, as an operator
/// reads it. No number is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClosedNumbers {
    /// The `PERSON`'s container id.
    pub person: Uuid,
    /// The Registry's `Patient.id`s the feed ties to it.
    pub patients: Vec<String>,
    /// Since when its numbers open nothing.
    pub since: jiff::Timestamp,
    /// When the Registry was asked last.
    pub asked_at: jiff::Timestamp,
    /// Why they stay closed.
    pub answer: StaysClosed,
    /// What to check before they are opened by hand.
    pub to_check: &'static str,
}

/// The `PERSON`s whose numbers are closed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Closed {
    /// How many the Registry is still to be asked about for the first time.
    pub to_ask: u64,
    /// Those it was asked about, the longest ago first.
    pub stay_closed: Vec<ClosedNumbers>,
}

/// What an operator opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Opened {
    /// The `PERSON` its numbers find again.
    pub person: Uuid,
}

/// What one step of the asking did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosedStep {
    /// One `PERSON` was opened.
    Opened,
    /// One stays closed, for now.
    Stays(StaysClosed),
    /// A `PERSON` changed while the Registry was asked, which is asked again.
    Changed,
    /// Nobody is due.
    Idle,
    /// Another replica asks.
    Busy,
}

impl FerroEhrService {
    /// Asks `registry` who has the numbers of the next closed `PERSON`, one it was not asked
    /// about yet first, then one it was asked about ten minutes ago or longer.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer, and when the Registry does not,
    /// which leaves the `PERSON` closed for want of an answer.
    pub async fn pmir_ask_closed_next(
        &self,
        registry: &Subscription,
    ) -> Result<ClosedStep, ReadBackError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !locked {
            tx.rollback().await?;
            return Ok(ClosedStep::Busy);
        }
        let next: Option<Uuid> = sqlx::query_scalar(
            "SELECT person_id FROM pmir_closed_number \
              WHERE opened_at IS NULL \
                AND (asked_at IS NULL OR asked_at < now() - interval '10 minutes') \
              ORDER BY asked_at NULLS FIRST, person_id LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(person) = next else {
            tx.rollback().await?;
            return Ok(ClosedStep::Idle);
        };
        let seen = held_by(&mut tx, person).await?;
        let (answer, failed) = match self.judged_by_registry(registry, &seen).await {
            Ok(answer) => (answer, None),
            Err(ReadBackError::Registry(error)) => (Some(StaysClosed::NoAnswer), Some(error)),
            Err(error) => {
                tx.rollback().await?;
                return Err(error);
            }
        };
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design (#8881), a commit or a message can have added a number or a tie
        // since, which the Registry was not asked about.
        if held_by(&mut tx, person).await? != seen {
            tx.rollback().await?;
            return Ok(ClosedStep::Changed);
        }
        let statement = if answer.is_some() {
            "UPDATE pmir_closed_number SET asked_at = now(), answer = $2 WHERE person_id = $1"
        } else {
            "DELETE FROM pmir_closed_number WHERE person_id = $1 AND $2::text IS NULL"
        };
        sqlx::query(statement)
            .bind(person)
            .bind(answer)
            .execute(&mut *tx)
            .await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        if let Some(error) = failed {
            return Err(error.into());
        }
        Ok(answer.map_or(ClosedStep::Opened, ClosedStep::Stays))
    }

    /// Why the numbers of `seen` stay closed by what `registry` states; `None` when they
    /// are the `PERSON`'s own.
    async fn judged_by_registry(
        &self,
        registry: &Subscription,
        seen: &Seen,
    ) -> Result<Option<StaysClosed>, ReadBackError> {
        for row in &seen.rows {
            let Some(patients) = self.patients_with(registry, row).await? else {
                return Ok(Some(StaysClosed::NoAnswer));
            };
            if !patients.is_subset(&seen.patients) {
                return Ok(Some(StaysClosed::AnotherPatient));
            }
            if patients.is_empty() && !seen.patients.is_empty() {
                return Ok(Some(StaysClosed::NotThePatient));
            }
        }
        Ok(None)
    }

    /// The `PERSON`s whose numbers are closed, each listed one recorded as read by the
    /// request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer or the audit trail refuses a record.
    pub(super) async fn closed_numbers(&self) -> Result<Closed, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let to_ask: i64 =
            sqlx::query_scalar("SELECT count(*) FROM pmir_closed_number WHERE asked_at IS NULL")
                .fetch_one(&mut *conn)
                .await
                .map_err(StorageError::from)?;
        let rows: Vec<(
            Uuid,
            Vec<String>,
            jiff_sqlx::Timestamp,
            jiff_sqlx::Timestamp,
            StaysClosed,
        )> = sqlx::query_as(
            "SELECT c.person_id, \
                    ARRAY(SELECT i.pix_id FROM pmir_identity i \
                           WHERE i.person_id = c.person_id AND i.merged_into IS NULL ORDER BY 1), \
                    c.since, c.asked_at, c.answer \
               FROM pmir_closed_number c \
              WHERE c.asked_at IS NOT NULL AND c.opened_at IS NULL \
              ORDER BY c.asked_at, c.person_id",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        drop(conn);
        let mut stay_closed = Vec::with_capacity(rows.len());
        for (person, patients, since, asked_at, answer) in rows {
            self.record_party_access(
                EventActionCode::Read,
                format!("{OBJECT_CLOSED}:{person}"),
                Some(LIST),
            )
            .await?;
            stay_closed.push(ClosedNumbers {
                person,
                patients,
                since: since.to_jiff(),
                asked_at: asked_at.to_jiff(),
                answer,
                to_check: TO_CHECK,
            });
        }
        Ok(Closed {
            to_ask: u64::try_from(to_ask).unwrap_or_default(),
            stay_closed,
        })
    }

    /// How many `PERSON`s have closed numbers, and how many of them stayed closed after
    /// the Registry was asked.
    ///
    /// # Errors
    /// [`StorageError::Database`] when the store does not answer.
    pub async fn pmir_closed_count(&self) -> Result<(i64, i64), StorageError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_as(
            "SELECT count(*), count(asked_at) FROM pmir_closed_number WHERE opened_at IS NULL",
        )
        .fetch_one(&mut *conn)
        .await?)
    }

    /// Opens the numbers of the `PERSON` `person` for `reason`, by the request's operator,
    /// who has checked what the list says.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a `PERSON` whose numbers are not closed,
    /// [`ServiceError::Conflict`] for one the Registry was not asked about yet,
    /// [`ServiceError::BadRequest`] for an empty or overlong reason or outside a request
    /// naming its operator, and [`ServiceError`] when the store or the audit trail refuses.
    pub async fn pmir_open_numbers(
        &self,
        person: Uuid,
        reason: &str,
    ) -> Result<Opened, ServiceError> {
        let operator = operator()?;
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > REASON_LIMIT {
            return Err(ServiceError::precondition(format!(
                "opening the numbers of a PERSON needs a reason of 1 to {REASON_LIMIT} characters"
            )));
        }
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let asked: Option<bool> = sqlx::query_scalar(
            "SELECT asked_at IS NOT NULL FROM pmir_closed_number \
              WHERE person_id = $1 AND opened_at IS NULL FOR UPDATE",
        )
        .bind(person)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        match asked {
            None => {
                return Err(ServiceError::not_found(
                    Missing::VersionedObject,
                    format!("the numbers of the PERSON {person} are not closed"),
                ));
            }
            Some(false) => {
                return Err(ServiceError::conflict(format!(
                    "the Registry was not asked about the numbers of the PERSON {person} yet: a \
                     running replica does, and opens them when they are the patient's"
                )));
            }
            Some(true) => {}
        }
        sqlx::query(
            "UPDATE pmir_closed_number SET opened_at = now(), opened_by = $2, reason = $3 \
              WHERE person_id = $1",
        )
        .bind(person)
        .bind(&operator)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let record = self.party_record(
            EventActionCode::Update,
            format!("{OBJECT_CLOSED}:{person}"),
            Some(OPEN),
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(
            %person,
            operator,
            "an operator opened the numbers of a PERSON the Registry left closed"
        );
        Ok(Opened { person })
    }
}

/// The operation of a list of the closed `PERSON`s.
const LIST: &str = "admin_pmir_closed_numbers_list";
/// The operation of opening one.
const OPEN: &str = "admin_pmir_closed_numbers_open";

/// What the store holds of a closed `PERSON`.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// Its numbers, without a sign-in's.
    rows: Vec<plan::Row>,
    /// The Registry's `Patient.id`s the feed ties to it, a merged one left out.
    patients: BTreeSet<String>,
}

/// What the store holds of the `PERSON` `person`, read on `conn`.
async fn held_by(conn: &mut PgConnection, person: Uuid) -> Result<Seen, StorageError> {
    let rows = plan::unannounced(conn, person, &[]).await?;
    let patients: Vec<String> = sqlx::query_scalar(
        "SELECT pix_id FROM pmir_identity WHERE person_id = $1 AND merged_into IS NULL",
    )
    .bind(person)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Seen {
        rows,
        patients: patients.into_iter().collect(),
    })
}

/// The asking of one replica, one `PERSON` after the other while one is due.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
pub(super) async fn asker(service: Arc<FerroEhrService>, registry: Subscription) {
    loop {
        match Box::pin(service.pmir_ask_closed_next(&registry)).await {
            Ok(ClosedStep::Idle | ClosedStep::Busy) => tokio::time::sleep(IDLE).await,
            Ok(ClosedStep::Opened | ClosedStep::Stays(_) | ClosedStep::Changed) => {}
            Err(error) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry could not be asked who has the numbers of a closed PERSON; it \
                     is asked again"
                );
                tokio::time::sleep(PAUSE).await;
            }
        }
    }
}
