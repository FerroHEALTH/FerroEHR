// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reading back of the tied patients after the feed was stopped (#8342).
//!
//! The Registry is asked for the state of each patient the feed tied to a
//! `PERSON` or merged, one at a time and in id order (ITI-78, PDQm 3.2.0
//! §2:3.78.4.3). A state that differs from the store is stored as a message and
//! applied by the one apply path, so no second rule decides what a merge, its
//! undoing or a moved identifier does. The place reached is kept after each
//! patient, so a restart goes on there, and one replica reads at a time. Nothing
//! is written at the Registry. A patient without a `PERSON` who has a claim on a number is
//! read back as well (`claim_ended`).
//!
//! No answer for a patient proves nothing: a Supplier may leave a merged patient
//! out (§2:3.78.4.1.3, Case 6). It changes nothing here, and at the end one
//! refused message names every such patient for an operator, whose retry has them
//! all read again. No specification governs the reading back: our own design.

use std::collections::BTreeSet;

use ihe_iti::pdqm::error::PdqmError;
use ihe_iti::pmir::feed::PatientIdentity;
use sqlx::{Connection as _, PgConnection};
use uuid::Uuid;

use super::apply::parts::waits;
use super::claim_ended::{self, Heard};
use super::in_doubt::answer::waits_for;
use super::number::{self, Held};
use super::plan::{self, Identity};
use super::receive::{Answer, Origin, identities, state};
use super::subscribe::Subscription;
use super::{ChangeKind, FeedEvent, left_out};
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The advisory lock key the reading replica holds ("pmib" in ASCII).
const LOCK: i64 = 0x706d_6962;

/// The advisory lock a receipt shares and the storing of a state read back
/// holds alone, so no message is received unseen between the two ("pmir" in
/// reverse).
pub(super) const RECEIPT_LOCK: i64 = 0x7269_6d70;

/// The longest line of survivors followed at the Registry.
const LINE: usize = 16;

/// What one step of the reading back did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBack {
    /// None is under way, or it ended.
    Idle,
    /// Another replica holds it.
    Busy,
    /// One patient was read.
    Read,
}

/// Why a step of the reading back failed; it goes on at the same patient.
#[derive(Debug, thiserror::Error)]
pub enum ReadBackError {
    /// The Registry did not answer the retrieve.
    #[error("the Patient Identity Registry did not answer the read of a patient")]
    Registry(#[from] PdqmError),
    /// The store did not answer.
    #[error(transparent)]
    Service(#[from] ServiceError),
}

impl From<StorageError> for ReadBackError {
    fn from(error: StorageError) -> Self {
        Self::Service(error.into())
    }
}

impl From<sqlx::Error> for ReadBackError {
    fn from(error: sqlx::Error) -> Self {
        Self::Service(ServiceError::from(StorageError::from(error)))
    }
}

/// What reading one patient back came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct OneRead {
    /// Why the Registry did not settle all of it; `None` when it did.
    pub(super) open: Option<Held>,
    /// Whether a claim of the patient on a number ended.
    pub(super) ended: bool,
}

/// What the Registry states of a patient, held against the store.
#[derive(Debug, PartialEq, Eq)]
enum Stated {
    /// What the store holds.
    Same,
    /// Something else: the changes that make up for it, in order.
    Differs(Vec<FeedEvent>),
    /// What the store holds, without a number of a patient who waits to be merged into this
    /// one (#8878).
    LeavesOut(Box<FeedEvent>),
    /// Nothing that can be read, for the patient or for one it leads to, and which of these.
    Unanswered(Held),
}

/// What reading one patient back once more came to ([`FerroEhrService::make_up`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MadeUp {
    /// The store holds what the Registry states.
    Agrees,
    /// What differs is stored as a message to apply.
    Stored,
    /// An operator has the same message before them already.
    Refused,
    /// The Registry states nothing of the patient, or of one they lead to, and which of these.
    Unanswered(Held),
    /// A message about one of the patients concerned was received since the read began.
    Overtaken,
}

impl MadeUp {
    /// Whether the Registry answered; `None` when the answer may be the older state.
    pub(super) const fn answered(self) -> Option<bool> {
        match self {
            Self::Agrees | Self::Stored | Self::Refused => Some(true),
            Self::Unanswered(_) => Some(false),
            Self::Overtaken => None,
        }
    }
}

impl FerroEhrService {
    /// Reads the next tied patient back from the Registry of `registry`.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer; the
    /// next step reads the same patient.
    pub async fn pmir_read_back_next(
        &self,
        registry: &Subscription,
    ) -> Result<ReadBack, ReadBackError> {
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
            return Ok(ReadBack::Busy);
        }
        let row: Option<(Option<String>, Vec<String>)> = sqlx::query_as(
            "SELECT read_through, unanswered FROM pmir_feed WHERE reading_since IS NOT NULL \
             FOR UPDATE",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some((through, unanswered)) = row else {
            return Ok(ReadBack::Idle);
        };
        let next: Option<(String, bool)> = sqlx::query_as(
            "SELECT pix_id, bool_or(tied) FROM ( \
               (SELECT pix_id, true FROM pmir_identity \
                 WHERE (person_id IS NOT NULL OR merged_into IS NOT NULL) \
                   AND ($1::text IS NULL OR pix_id > $1) ORDER BY pix_id LIMIT 1) \
               UNION ALL (SELECT pix_id, false FROM pmir_number_claim \
                 WHERE $1::text IS NULL OR pix_id > $1 ORDER BY pix_id LIMIT 1)) n (pix_id, tied) \
             GROUP BY pix_id ORDER BY pix_id LIMIT 1",
        )
        .bind(through)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((patient, tied)) = next else {
            self.finish_reading(&mut tx, registry, unanswered).await?;
            self.commit_act_recorded(tx, Vec::new()).await?;
            return Ok(ReadBack::Idle);
        };
        let read = if tied {
            self.read_one(&mut tx, registry, &patient).await?
        } else {
            self.read_claimant(&mut tx, registry, &patient).await?
        };
        // NOTE: our own design, a message about the patient came in meanwhile, so the state read
        // may be the older one: the step is dropped and the patient is read again.
        let Some(read) = read else {
            return Ok(ReadBack::Read);
        };
        sqlx::query(
            "UPDATE pmir_feed SET read_through = $1, patients_read = patients_read + 1, \
               unanswered = CASE WHEN $2 THEN unanswered ELSE array_append(unanswered, $1) END",
        )
        .bind(&patient)
        .bind(read.open.is_none())
        .execute(&mut *tx)
        .await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        drop(conn);
        if read.ended {
            self.settle_doubt_after().await;
        }
        Ok(ReadBack::Read)
    }

    /// Reads `patient` back in `tx`: what differs is stored as a message, which says itself
    /// what becomes of their claims, and else each claim is asked about. `None` when a message
    /// about them was received meanwhile.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry does not state the patient, or the store does not
    /// answer.
    pub(super) async fn read_one(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Option<OneRead>, ReadBackError> {
        let stated = self.stated(&mut *tx, registry, patient).await?;
        // NOTE: our own design (#8879), the claims are asked about before a lock of the receipt is
        // taken, so no message waits for the Registry.
        let heard = match stated {
            Stated::Same | Stated::LeavesOut(_) => self.ask_claims(tx, registry, patient).await?,
            Stated::Differs(_) | Stated::Unanswered(_) => Heard::default(),
        };
        let made_up = match stated {
            Stated::Same => MadeUp::Agrees,
            Stated::Unanswered(held) => MadeUp::Unanswered(held),
            Stated::LeavesOut(_) | Stated::Differs(_) => {
                self.make_up(tx, registry, patient).await?
            }
        };
        Ok(match made_up {
            MadeUp::Overtaken => None,
            MadeUp::Agrees | MadeUp::Stored | MadeUp::Refused => {
                Some(claim_ended::settle(tx, patient, heard).await?)
            }
            MadeUp::Unanswered(held) => {
                number::later(tx, patient, None, held).await?;
                Some(OneRead {
                    open: Some(held),
                    ended: false,
                })
            }
        })
    }

    /// Reads `patient` once more and stores what still differs as a message.
    pub(super) async fn make_up(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<MadeUp, ReadBackError> {
        let newest = newest_received(tx).await?;
        let (events, differs) = match self.stated(&mut *tx, registry, patient).await? {
            Stated::Same => return Ok(MadeUp::Agrees),
            Stated::Unanswered(held) => return Ok(MadeUp::Unanswered(held)),
            Stated::LeavesOut(own) => (vec![*own], false),
            Stated::Differs(events) => (events, true),
        };
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(RECEIPT_LOCK)
            .execute(&mut *tx)
            .await?;
        let overtaken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pmir_message \
             WHERE sequence > COALESCE($1, 0) AND identities && $2)",
        )
        .bind(newest)
        .bind(identities(&events))
        .fetch_one(&mut *tx)
        .await?;
        if overtaken {
            return Ok(MadeUp::Overtaken);
        }
        if !differs {
            left_out::put_in_question(tx, &events).await?;
            return Ok(MadeUp::Agrees);
        }
        Ok(if self.store_read(tx, registry, &events).await? {
            MadeUp::Stored
        } else {
            MadeUp::Refused
        })
    }

    /// Stores `events` as a message found by reading back, unless an operator
    /// has the same one before them already and can retry it; whether it did.
    pub(super) async fn store_read(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        events: &[FeedEvent],
    ) -> Result<bool, ReadBackError> {
        if waits(tx, events).await? {
            return Ok(false);
        }
        let message_id = format!("read-back-{}", Uuid::now_v7());
        Self::store_message(
            tx,
            registry.sender(),
            (&message_id, Origin::ReadBack),
            events,
        )
        .await?;
        tracing::warn!(
            message_id,
            changes = events.len(),
            "a tied patient differs from the Patient Identity Registry: the change is worked in"
        );
        Ok(true)
    }

    /// Ends the reading back: the feed is whole again, and one message names the
    /// patients `unanswered`, for an operator.
    async fn finish_reading(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        unanswered: Vec<String>,
    ) -> Result<(), ReadBackError> {
        if !unanswered.is_empty() {
            let named: Vec<FeedEvent> = unanswered.into_iter().map(FeedEvent::unanswered).collect();
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(RECEIPT_LOCK)
                .execute(&mut *tx)
                .await?;
            self.store_read(tx, registry, &named).await?;
        }
        let read: i64 = sqlx::query_scalar(
            "UPDATE pmir_feed SET reading_since = NULL, read_through = NULL, unanswered = '{}', \
               behind_until = now() RETURNING patients_read",
        )
        .fetch_one(&mut *tx)
        .await?;
        tracing::info!(
            patients = read,
            "every tied patient has been read back from the Patient Identity Registry"
        );
        Ok(())
    }

    /// What the Registry states of `patient`, held against the store.
    async fn stated(
        &self,
        tx: &mut PgConnection,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Stated, ReadBackError> {
        let own = match self.read_patient(registry, patient).await? {
            Answer::Stands(own) => own,
            Answer::NotInUse => return Ok(Stated::Unanswered(Held::PatientUnknown)),
            Answer::Unreadable => return Ok(Stated::Unanswered(Held::AnswerUnreadable)),
        };
        let known = plan::identity(tx, patient).await?.unwrap_or_default();
        if !plan::differs(tx, &known, &own).await?
            && !self.fills(tx, &known, &own).await?
            && !waits_for(tx, patient).await?
        {
            // NOTE: our own design (#8878), nothing is written here, since the Registry may be asked
            // again and a receipt would wait for the row.
            if left_out::leaves_out(tx, &own).await? {
                return Ok(Stated::LeavesOut(Box::new(own)));
            }
            return Ok(Stated::Same);
        }
        Ok(match self.concerned(tx, registry, &known, own).await? {
            Some(events) => Stated::Differs(events),
            None => Stated::Unanswered(Held::RelatedUnanswered),
        })
    }

    /// `own`, what the Registry states of a patient the store holds as `known`, with
    /// what it states of each patient that concerns: `None` when it states nothing of
    /// one of them.
    pub(super) async fn concerned(
        &self,
        conn: &mut PgConnection,
        registry: &Subscription,
        known: &Identity,
        own: FeedEvent,
    ) -> Result<Option<Vec<FeedEvent>>, ReadBackError> {
        // The survivor a merge leaves is stated before the patient, and who has an
        // identifier of theirs in the store after them, as a message of the feed does.
        let mut events = Vec::new();
        let mut after: BTreeSet<String> = own.replaced_by.iter().cloned().collect();
        if own.kind != ChangeKind::Merge {
            if let Some(survivor) = known.merged_into.clone()
                && !self.follow(registry, survivor, &mut events).await?
            {
                return Ok(None);
            }
            after.extend(plan::carriers(conn, known, &own.identifiers).await?);
        }
        if !events.contains(&own) {
            events.push(own);
        }
        for other in after {
            if !self.follow(registry, other, &mut events).await? {
                return Ok(None);
            }
        }
        Ok(Some(events))
    }

    /// Whether `own` states a name, a date of birth or a sex that the `PERSON` of
    /// `known` holds none of.
    async fn fills(
        &self,
        tx: &mut PgConnection,
        known: &Identity,
        own: &FeedEvent,
    ) -> Result<bool, ReadBackError> {
        let (Some(person), Some(stated)) = (known.person, &own.demographics) else {
            return Ok(false);
        };
        let Some((template, body)) = plan::stored(tx, person).await? else {
            return Ok(false);
        };
        Ok(!self.unheld(&template, &body, stated).await?.is_empty())
    }

    /// Adds to `events` what the Registry states of `patient` and of each
    /// survivor it leads to; `false` when it states nothing of one of them, or
    /// the line does not end.
    pub(super) async fn follow(
        &self,
        registry: &Subscription,
        patient: String,
        events: &mut Vec<FeedEvent>,
    ) -> Result<bool, ReadBackError> {
        let mut next = patient;
        for _ in 0..LINE {
            if events.iter().any(|event| event.id == next) {
                return Ok(true);
            }
            let Answer::Stands(event) = self.read_patient(registry, &next).await? else {
                return Ok(false);
            };
            let survivor = event
                .replaced_by
                .clone()
                .filter(|_| event.kind == ChangeKind::Merge);
            events.push(event);
            let Some(survivor) = survivor else {
                return Ok(true);
            };
            next = survivor;
        }
        Ok(false)
    }

    /// What the Registry states of `patient`.
    pub(super) async fn read_patient(
        &self,
        registry: &Subscription,
        patient: &str,
    ) -> Result<Answer, ReadBackError> {
        let retrieved = match registry.patient(patient).await {
            Ok(Some(retrieved)) => retrieved,
            Ok(None) => return Ok(Answer::NotInUse),
            // NOTE: our own design, an answer that is no Patient will not become one by asking
            // again, so an operator hears of it and the reading goes on.
            Err(error @ (PdqmError::Malformed(_) | PdqmError::NoId)) => {
                unreadable(&error);
                return Ok(Answer::Unreadable);
            }
            Err(error) => return Err(error.into()),
        };
        match PatientIdentity::read(0, retrieved.patient()) {
            Ok(identity) => Ok(match state(&identity, self.pmir_kept()) {
                Answer::Stands(event) if event.id != patient => Answer::Unreadable,
                answer => answer,
            }),
            Err(error) => {
                unreadable(&error);
                Ok(Answer::Unreadable)
            }
        }
    }
}

/// The last message received by now, one whose receipt is still under way included.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn newest_received(tx: &mut PgConnection) -> Result<Option<i64>, StorageError> {
    // NOTE: PostgreSQL 19, Explicit Locking: a lock acquired after a savepoint is released when
    // the savepoint is rolled back, so no receipt waits while the Registry is asked.
    let mut held = tx.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(RECEIPT_LOCK)
        .execute(&mut *held)
        .await?;
    let newest = sqlx::query_scalar("SELECT max(sequence) FROM pmir_message")
        .fetch_one(&mut *held)
        .await?;
    held.rollback().await?;
    Ok(newest)
}

/// Logs that an answer of the Registry about a patient does not read, for `error`,
/// which names no value.
pub(super) fn unreadable(error: &(dyn std::error::Error + 'static)) {
    tracing::warn!(
        error = %crate::error::ErrorChain::new(error),
        "an answer of the Patient Identity Registry about a patient does not read"
    );
}
