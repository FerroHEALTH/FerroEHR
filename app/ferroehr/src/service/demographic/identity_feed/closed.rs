// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PERSON`s whose numbers open nothing until the Registry was asked (#8881).
//!
//! A refill that writes the patient identifier rows a store had lost closes each `PERSON`
//! it writes them for (`party_binding::grants::caller::closed`), because a number
//! the Registry took away meanwhile still stands in the body. A task of its own asks the
//! Registry who has each number (ITI-78, PDQm 3.2.0 §2:3.78.4.1), of a few `PERSON`s at a time.
//! It opens one that is a patient of the Registry when nobody else has a number of theirs,
//! and one the feed ties to nobody when nobody has, or when one patient the feed never
//! named has them all: a delete received meanwhile left no trace of whose `PERSON` it was.
//! Every other one stays closed, is asked about again ever less often and is listed for an
//! operator, who can open it by hand. An EHR id, a care relationship and a record subject
//! find the record all the same. No specification governs this: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::{APPLY_LOCK, IDLE};
use super::holders::Holding;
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

/// How many `PERSON`s the Registry is asked about at the same time.
const AT_ONCE: i64 = 8;

/// What an operator has to have checked before they open a `PERSON` by hand.
const TO_CHECK: &str = "the Registry must give each number in this PERSON to this patient and to \
     nobody else: compare them there, and take out of the PERSON each number it does not";

/// What they have to do instead while a merge of the patient waits.
const TO_DECIDE: &str = "a merge of this patient waits for an administrator, and until then the \
     Registry can name the other patient of it for a number that is theirs: take no number out of \
     the PERSON for that, and decide the merge first, which `ferroehr pmir list` shows";

/// What an operator has to do before they open the closed `PERSON` `person` by hand, read on
/// `conn`.
async fn to_check(conn: &mut PgConnection, person: Uuid) -> Result<&'static str, StorageError> {
    let waits: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pmir_waiting WHERE person_id = $1 AND survivor_pix IS NOT NULL)",
    )
    .bind(person)
    .fetch_one(&mut *conn)
    .await?;
    Ok(if waits { TO_DECIDE } else { TO_CHECK })
}

/// What the Registry says of the numbers of a closed `PERSON`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "kebab-case")]
#[sqlx(type_name = "text", rename_all = "kebab-case")]
pub enum RegistryAnswer {
    /// The Registry gave no answer that reads.
    NoAnswer,
    /// The Registry gives one of the numbers to somebody else.
    AnotherPatient,
    /// The `PERSON` is a patient of the Registry, which gives one of the numbers to nobody.
    NotThePatient,
    /// The numbers are this patient's.
    ThePatient,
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
    pub answer: RegistryAnswer,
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
    /// What the Registry said last; `null` when none is configured to ask.
    pub answer: Option<RegistryAnswer>,
    /// What to check at the Registry all the same, when it did not say that the numbers are
    /// theirs.
    pub to_check: Option<&'static str>,
}

/// What the asking did about one closed `PERSON`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosedStep {
    /// It was opened.
    Opened,
    /// It stays closed, for now.
    Stays(RegistryAnswer),
    /// It changed while the Registry was asked, which is asked again.
    Changed,
}

impl FerroEhrService {
    /// Asks `registry` who has the numbers of the next closed `PERSON`s, a few of them
    /// at the same time: those it was not asked about yet first, then those that are due
    /// again, which is later after each answer that leaves them closed. None when nobody is
    /// due.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer, and when the Registry does not,
    /// which leaves the `PERSON`s closed for want of an answer.
    pub async fn pmir_ask_closed_next(
        &self,
        registry: &Subscription,
    ) -> Result<Vec<ClosedStep>, ReadBackError> {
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
            return Ok(Vec::new());
        }
        let due: Vec<Uuid> = sqlx::query_scalar(
            "SELECT person_id FROM pmir_closed_number \
              WHERE opened_at IS NULL \
                AND (asked_at IS NULL OR asked_at < now() - least(interval '1 day', \
                      interval '10 minutes' * power(2, least(greatest(answers, 1) - 1, 8)))) \
              ORDER BY asked_at NULLS FIRST, person_id LIMIT $1",
        )
        .bind(AT_ONCE)
        .fetch_all(&mut *tx)
        .await?;
        if due.is_empty() {
            tx.rollback().await?;
            return Ok(Vec::new());
        }
        let mut asked = Vec::with_capacity(due.len());
        for person in due {
            asked.push((person, held_by(&mut tx, person).await?));
        }
        let said = futures::future::join_all(
            asked
                .iter()
                .map(|(_, seen)| self.judged_by_registry(registry, seen)),
        )
        .await;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await?;
        let mut steps = Vec::with_capacity(asked.len());
        let mut failed = None;
        for ((person, seen), said) in asked.iter().zip(said) {
            // NOTE: our own design (#8881), a commit or a message can have added a number or a
            // tie since, which the Registry was not asked about.
            if held_by(&mut tx, *person).await? != *seen {
                steps.push(ClosedStep::Changed);
                continue;
            }
            let (answer, counts) = match said {
                Ok(judged) => (settled(&mut tx, judged).await?, 1),
                Err(ReadBackError::Registry(error)) => {
                    failed = Some(error);
                    (RegistryAnswer::NoAnswer, 0)
                }
                Err(error) => return Err(error),
            };
            if answer == RegistryAnswer::ThePatient {
                sqlx::query("DELETE FROM pmir_closed_number WHERE person_id = $1")
                    .bind(person)
                    .execute(&mut *tx)
                    .await?;
                steps.push(ClosedStep::Opened);
            } else {
                note(&mut tx, *person, answer, counts).await?;
                steps.push(ClosedStep::Stays(answer));
            }
        }
        self.commit_act_recorded(tx, Vec::new()).await?;
        failed.map_or(Ok(steps), |error| Err(error.into()))
    }

    /// Whose the numbers of `seen` are by what `registry` states.
    async fn judged_by_registry(
        &self,
        registry: &Subscription,
        seen: &Seen,
    ) -> Result<Judged, ReadBackError> {
        let mut found = BTreeSet::new();
        for row in &seen.rows {
            let Some(Holding { patients, .. }) = self.patients_with(registry, row).await? else {
                return Ok(Judged::Said(RegistryAnswer::NoAnswer));
            };
            if seen.patients.is_empty() {
                found.insert(patients);
            } else if !patients.is_subset(&seen.patients) {
                return Ok(Judged::Said(RegistryAnswer::AnotherPatient));
            } else if patients.is_empty() {
                return Ok(Judged::Said(RegistryAnswer::NotThePatient));
            }
        }
        // What an untied PERSON's numbers were answered with, each different answer once.
        let mut found = found.into_iter();
        Ok(match (found.next(), found.next()) {
            (None, _) => Judged::Said(RegistryAnswer::ThePatient),
            (Some(_), Some(_)) => Judged::Said(RegistryAnswer::AnotherPatient),
            (Some(holders), None) => {
                let mut holders = holders.into_iter();
                match (holders.next(), holders.next()) {
                    (None, _) => Judged::Said(RegistryAnswer::ThePatient),
                    (Some(sole), None) => Judged::Sole(sole),
                    (Some(_), Some(_)) => Judged::Said(RegistryAnswer::AnotherPatient),
                }
            }
        })
    }

    /// The `PERSON`s whose numbers are closed, each listed one recorded as read by the
    /// request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer or the audit trail refuses a record.
    pub(super) async fn closed_numbers(&self) -> Result<Closed, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let to_ask: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pmir_closed_number WHERE asked_at IS NULL AND opened_at IS NULL",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let rows: Vec<(
            Uuid,
            Vec<String>,
            jiff_sqlx::Timestamp,
            jiff_sqlx::Timestamp,
            RegistryAnswer,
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
                to_check: to_check(&mut conn, person).await?,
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

    /// Opens the numbers of the `PERSON` `person` for `reason`, by the request's operator.
    ///
    /// `registry` is asked at once, whatever it said before. The numbers open when they are
    /// the patient's, and on the reason alone when no answer comes or no `registry` is
    /// configured; the row keeps which it was. A number that is not theirs is told first,
    /// and the next call with the same answer opens them, since the operator has checked.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a `PERSON` whose numbers are not closed,
    /// [`ServiceError::Conflict`] when the Registry answers now that a number is not theirs,
    /// or the `PERSON` changed meanwhile,
    /// [`ServiceError::BadRequest`] for an empty or overlong reason or outside a request
    /// naming its operator, and [`ServiceError`] when the store or the audit trail refuses.
    pub async fn pmir_open_numbers(
        &self,
        person: Uuid,
        reason: &str,
        registry: Option<&Subscription>,
    ) -> Result<Opened, ServiceError> {
        let operator = operator()?;
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > REASON_LIMIT {
            return Err(ServiceError::precondition(format!(
                "opening the numbers of a PERSON needs a reason of 1 to {REASON_LIMIT} characters"
            )));
        }
        let asked = match registry {
            Some(registry) => Some(self.asked_now(person, registry).await?),
            None => None,
        };
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        // NOTE: our own design (#8881), the lock an apply holds alone, so no message names the
        // patient between the look and the opening.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let before = last_answer(&mut tx, person).await?;
        let to_check = to_check(&mut tx, person).await?;
        let mut answer = before;
        if let Some((seen, judged)) = asked {
            if held_by(&mut tx, person).await? != seen {
                return Err(ServiceError::conflict(format!(
                    "the PERSON {person} changed while the Registry was asked: run it again"
                )));
            }
            let now = settled(&mut tx, judged).await?;
            if now != RegistryAnswer::NoAnswer || before.is_none() {
                note(&mut tx, person, now, 1).await?;
                answer = Some(now);
            }
            if before != Some(now)
                && matches!(
                    now,
                    RegistryAnswer::AnotherPatient | RegistryAnswer::NotThePatient
                )
            {
                self.commit_act_recorded(tx, Vec::new()).await?;
                return Err(ServiceError::conflict(format!(
                    "the Registry was asked about the PERSON {person} just now and does not give \
                     it each number: {to_check}. Then run it again, which opens them"
                )));
            }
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
            ?answer,
            "an operator opened the closed numbers of a PERSON"
        );
        Ok(Opened {
            person,
            answer,
            to_check: (answer != Some(RegistryAnswer::ThePatient)).then_some(to_check),
        })
    }

    /// What `registry` says now of the closed `PERSON` `person`, and what the store held of
    /// it then.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a `PERSON` whose numbers are not closed, and
    /// [`ServiceError`] when the store does not answer. A Registry that does not is no error.
    async fn asked_now(
        &self,
        person: Uuid,
        registry: &Subscription,
    ) -> Result<(Seen, Judged), ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        last_answer(&mut conn, person).await?;
        let seen = held_by(&mut conn, person).await?;
        drop(conn);
        let judged = match self.judged_by_registry(registry, &seen).await {
            Ok(judged) => judged,
            Err(ReadBackError::Registry(error)) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry did not answer who has the numbers of a closed PERSON"
                );
                Judged::Said(RegistryAnswer::NoAnswer)
            }
            Err(ReadBackError::Service(error)) => return Err(error),
        };
        Ok((seen, judged))
    }
}

/// What the Registry's answer about a `PERSON` comes to.
#[derive(Debug)]
enum Judged {
    /// That, whatever the feed told.
    Said(RegistryAnswer),
    /// The feed ties the `PERSON` to nobody, and the one patient with this `Patient.id` has
    /// every number of it.
    Sole(String),
}

/// The answer of `judged`, on `tx` under [`APPLY_LOCK`]: a sole patient the feed never
/// named was given no number by it here, so the numbers in the `PERSON` are theirs.
async fn settled(tx: &mut PgConnection, judged: Judged) -> Result<RegistryAnswer, StorageError> {
    let sole = match judged {
        Judged::Said(answer) => return Ok(answer),
        Judged::Sole(sole) => sole,
    };
    let named: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pmir_identity WHERE pix_id = $1) \
             OR EXISTS (SELECT FROM pmir_message WHERE identities @> ARRAY[$1])",
    )
    .bind(&sole)
    .fetch_one(&mut *tx)
    .await?;
    Ok(if named {
        RegistryAnswer::AnotherPatient
    } else {
        RegistryAnswer::ThePatient
    })
}

/// Records on `tx` that the Registry was asked about `person` and said `answer`, which
/// `counts` towards the wait before it is asked again.
async fn note(
    tx: &mut PgConnection,
    person: Uuid,
    answer: RegistryAnswer,
    counts: i32,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_closed_number SET asked_at = now(), answer = $2, answers = answers + $3 \
          WHERE person_id = $1",
    )
    .bind(person)
    .bind(answer)
    .bind(counts)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The last answer about the closed `PERSON` `person`, read on `conn`; `None` while the
/// Registry was not asked.
///
/// # Errors
/// [`ServiceError::NotFound`] for a `PERSON` whose numbers are not closed, and
/// [`ServiceError`] when the store does not answer.
async fn last_answer(
    conn: &mut PgConnection,
    person: Uuid,
) -> Result<Option<RegistryAnswer>, ServiceError> {
    let closed: Option<(Option<RegistryAnswer>,)> = sqlx::query_as(
        "SELECT answer FROM pmir_closed_number WHERE person_id = $1 AND opened_at IS NULL",
    )
    .bind(person)
    .fetch_optional(&mut *conn)
    .await
    .map_err(StorageError::from)?;
    closed.map(|(answer,)| answer).ok_or_else(|| {
        ServiceError::not_found(
            Missing::VersionedObject,
            format!("the numbers of the PERSON {person} are not closed"),
        )
    })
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

/// The asking of one replica, a few `PERSON`s after the others while one is due.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
pub(super) async fn asker(service: Arc<FerroEhrService>, registry: Subscription) {
    loop {
        match Box::pin(service.pmir_ask_closed_next(&registry)).await {
            Ok(steps) if steps.is_empty() => tokio::time::sleep(IDLE).await,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the Registry could not be asked who has the numbers of the closed PERSONs; it \
                     is asked again"
                );
                tokio::time::sleep(PAUSE).await;
            }
        }
    }
}
