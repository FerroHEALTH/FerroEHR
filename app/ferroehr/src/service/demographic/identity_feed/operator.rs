// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's path for a refused ITI-93 message (#5725): list the
//! refused messages, retry one once its cause is fixed, or settle one.
//!
//! A **retry** puts the message back at its own arrival position, so the one
//! apply path applies it next under its lease, with the configuration and
//! grants then in force. It is refused when a message received after it
//! that names one of its patients was applied, refused or settled since: each
//! announcement states a patient's whole identifier set, so applying the older
//! one could roll the patient back. A **settlement** closes the message without
//! applying it, by an explicit decision with a reason: `discard` keeps its
//! splits, so what the Registry announced as split stays unresolved, and
//! `lift-splits` removes them, so those identifiers and record subjects
//! resolve as they did before the message. No settlement applies a message
//! by an operator's choice of `PERSON`, identifier or survivor: that would
//! assert an identity the Registry did not state. Every list, retry and
//! settlement is an access record naming the operator and the message. PMIR
//! leaves the Consumer's handling to its capabilities (PMIR 1.6.0
//! §2:3.93.4.1.3): our own design.

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::apply::parts::overtaking;
use super::approval::Waiting;
use super::closed::Closed;
use super::end_claims::NamedClaim;
use super::in_doubt::RecordInDoubt;
use super::merged;
use super::number::{NumberOfTwo, NumberToGive};
use super::receive::CHANNEL;
use super::standing::Standing;
use super::undone::reasoned;
use super::{ChangeKind, FeedEvent};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// The longest settlement reason kept, in characters.
pub const REASON_LIMIT: usize = 1000;

/// One refused message as an operator reads it: ids and counts, never an
/// identifier value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusedMessage {
    /// Its `MessageHeader.id`.
    pub message_id: String,
    /// The refusal's code ([`super::Refusal::code`]).
    pub reason: String,
    /// The kinds of what it says that the feed may not write, while the rest of it is
    /// applied ([`super::LeftOut::code`]).
    pub left_out: Vec<String>,
    /// When it was received.
    pub received_at: jiff::Timestamp,
    /// When its newest attempt refused it.
    pub refused_at: Option<jiff::Timestamp>,
    /// The apply attempts that ended.
    pub attempts: i32,
    /// The Registry's `Patient.id`s it names.
    pub identities: Vec<String>,
    /// The `PERSON`s whose identifiers or record subjects it keeps split.
    pub splits: Vec<SplitHolder>,
}

/// One `PERSON` a refused message keeps split, with how many of its
/// identifiers and record subjects stop resolving.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SplitHolder {
    /// The `PERSON`'s container id.
    pub person: Uuid,
    /// Its patient identifiers that stop resolving.
    pub identifiers: i64,
    /// Its record subjects that stop resolving.
    pub subjects: i64,
}

/// How an operator settles a refused message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    /// Close it without applying and keep its splits.
    Discard,
    /// Close it without applying and lift its splits.
    LiftSplits,
    /// Close it without applying, and end what its patients wait for whom the Registry does not
    /// have in use (#8879).
    EndClaims,
}

impl Decision {
    /// The decision's code, as the row and the wire carry it.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Discard => "discard",
            Self::LiftSplits => "lift-splits",
            Self::EndClaims => "end-claims",
        }
    }

    /// The decision a code names; `None` for any other text.
    #[must_use]
    pub fn of(code: &str) -> Option<Self> {
        match code {
            "discard" => Some(Self::Discard),
            "lift-splits" => Some(Self::LiftSplits),
            "end-claims" => Some(Self::EndClaims),
            _ => None,
        }
    }
}

/// The refused messages as the list answers them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusedList {
    /// The refused messages still to settle, oldest first.
    pub messages: Vec<RefusedMessage>,
    /// The merges and pseudonyms that wait for an administrator, oldest first.
    pub waiting: Vec<Waiting>,
    /// The merges that stand with a sign-in or a representation on a `PERSON` of theirs, or
    /// one that was refused for want of a confirmation: those first, then oldest first.
    pub standing_merges: Vec<merged::Standing>,
    /// How many merges stand that nobody confirmed, those listed among them.
    pub unconfirmed_merges: u64,
    /// The `PERSON`s with a sign-in or a representation that declare more than one pseudonym.
    pub several_pseudonyms: Vec<merged::Several>,
    /// The records whose pseudonym was in question and that wait for a person.
    pub records_in_doubt: Vec<RecordInDoubt>,
    /// The numbers the Registry states for more than one patient.
    pub numbers_of_two: Vec<NumberOfTwo>,
    /// The patients who wait for a number nobody else has any more.
    pub numbers_to_give: Vec<NumberToGive>,
    /// The `PERSON`s whose numbers open nothing until the Registry was asked.
    pub closed_numbers: Closed,
    /// Whether the feed is whole, and the last period it was not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed: Option<Standing>,
}

/// What a retry did: the message is back in the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Retried {
    /// The message retried.
    pub message_id: String,
    /// Its state now, `received`.
    pub state: &'static str,
}

/// What a settlement did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settled {
    /// The message settled.
    pub message_id: String,
    /// The decision.
    pub decision: Decision,
    /// The identifiers and record subjects whose split it lifted.
    pub lifted: u64,
    /// The claims on a number of another patient it ended.
    pub claims_ended: u64,
    /// Each claim of the patients it names, and why it ended or stays; for `end-claims` alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<NamedClaim>,
}

/// A `pmir_message` row as the list reads it.
type RefusedRow = (
    String,
    Option<String>,
    Vec<String>,
    jiff_sqlx::Timestamp,
    Option<jiff_sqlx::Timestamp>,
    i32,
    Vec<String>,
);

/// The state, the sequence, the identities and the events of a stored message, which one that
/// is done with keeps no more.
type Stored = (
    String,
    i64,
    Vec<String>,
    Option<sqlx::types::Json<Vec<FeedEvent>>>,
);

impl FerroEhrService {
    /// The refused messages still to settle, oldest first, each recorded as
    /// read by the request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer or the audit trail
    /// refuses a record.
    pub async fn pmir_refused(&self) -> Result<RefusedList, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<RefusedRow> = sqlx::query_as(
            "SELECT message_id, reason, left_out, received_at, refused_at, attempts, identities \
             FROM pmir_message WHERE state = 'refused' ORDER BY sequence, part",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let held: Vec<(String, Uuid, i64, i64)> = sqlx::query_as(
            "SELECT s.message_id, s.holder_id, \
                    count(*) FILTER (WHERE s.kind = 'identifier'), \
                    count(*) FILTER (WHERE s.kind = 'subject') \
             FROM pmir_suppression s JOIN pmir_message m ON m.message_id = s.message_id \
             WHERE m.state = 'refused' GROUP BY s.message_id, s.holder_id \
             ORDER BY s.message_id, s.holder_id",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let mut listed = Vec::with_capacity(rows.len());
        for (message_id, reason, left_out, received_at, refused_at, attempts, identities) in rows {
            let splits = held
                .iter()
                .filter(|(id, ..)| *id == message_id)
                .map(|(_, person, identifiers, subjects)| SplitHolder {
                    person: *person,
                    identifiers: *identifiers,
                    subjects: *subjects,
                })
                .collect();
            self.record_party_access(
                EventActionCode::Read,
                format!("{OBJECT}:{message_id}"),
                Some(LIST),
            )
            .await?;
            listed.push(RefusedMessage {
                message_id,
                reason: reason.unwrap_or_default(),
                left_out,
                received_at: received_at.to_jiff(),
                refused_at: refused_at.map(jiff_sqlx::Timestamp::to_jiff),
                attempts,
                identities,
                splits,
            });
        }
        drop(conn);
        Ok(RefusedList {
            messages: listed,
            waiting: self.waiting_rows(None).await?,
            standing_merges: self.pmir_standing_merges(None).await?,
            unconfirmed_merges: self.pmir_unconfirmed_count().await?,
            several_pseudonyms: self.pmir_several_pseudonyms().await?,
            records_in_doubt: self.records_in_doubt().await?,
            numbers_of_two: self.numbers_of_two().await?,
            numbers_to_give: self.numbers_to_give().await?,
            closed_numbers: self.closed_numbers().await?,
            feed: self.pmir_standing().await?,
        })
    }

    /// The number of refused messages still to settle.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_refused_count(&self) -> Result<u64, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM pmir_message WHERE state = 'refused'")
                .fetch_one(&mut *conn)
                .await
                .map_err(StorageError::from)?;
        let count = u64::try_from(count)
            .map_err(|error| ServiceError::internal("counting the refused messages", error))?;
        crate::telemetry::metrics::metrics()
            .pmir_messages_refused
            .record(count, &[]);
        Ok(count)
    }

    /// Puts the refused message `message_id` back at its arrival position,
    /// so the applier applies it next.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for no such message,
    /// [`ServiceError::Conflict`] for a message that is not refused or that a
    /// later one supersedes, which names one of its patients and is not still to apply,
    /// [`ServiceError::BadRequest`] outside a request naming its operator,
    /// and [`ServiceError`] when the store or the audit trail refuses.
    pub async fn pmir_retry(&self, message_id: &str) -> Result<Retried, ServiceError> {
        let operator = operator()?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        // NOTE: our own design, the applier holds this lock while it applies, so no later message
        // applies between the supersession check and the message's return to the queue.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let row: Option<Stored> = sqlx::query_as(
            "SELECT state, sequence, identities, events FROM pmir_message \
             WHERE message_id = $1 FOR UPDATE",
        )
        .bind(message_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let (state, sequence, identities, events) = row.ok_or_else(|| missing(message_id))?;
        if state != "refused" {
            return Err(ServiceError::conflict(format!(
                "the ITI-93 message {message_id} is {state}, not refused: only a refused message \
                 is retried"
            )));
        }
        // NOTE: our own design (#8342), a retry of the patients without an answer reads every tied
        // patient back and applies nothing the message says, so no later one supersedes it.
        let reads_back = events.as_ref().is_some_and(|events| {
            let mut events = events.0.iter();
            events.any(|event| event.kind == ChangeKind::Unanswered)
        });
        if !reads_back
            && let Some((later, state)) = overtaking(&mut tx, sequence, &identities).await?
        {
            return Err(overtaken(message_id, &later, &state));
        }
        // NOTE: our own design (#8840), an answer v6.0.0-rc21 refused is held from here on, so its
        // restriction is in force before it opens a record (GDPR Art. 18).
        if let Some(events) = events {
            Self::withhold_splits(&mut tx, message_id, &events.0).await?;
        }
        sqlx::query(
            "UPDATE pmir_message SET state = 'received', reason = NULL, stopped = 0, left_out = '{}', \
             leased_by = NULL, leased_until = NULL WHERE message_id = $1",
        )
        .bind(message_id)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(CHANNEL)
            .bind(message_id)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        let record = self.party_record(
            EventActionCode::Update,
            format!("{OBJECT}:{message_id}"),
            Some(RETRY),
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(message_id, operator, "a refused ITI-93 message is retried");
        Ok(Retried {
            message_id: message_id.to_owned(),
            state: "received",
        })
    }

    /// Has every tied patient read back from the Registry once the feed is found
    /// active, for what no check can see: a message an operator of the Registry
    /// passed over, or a subscription switched off and on between two checks.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] outside a request naming its operator, and
    /// [`ServiceError`] when the store or the audit trail refuses.
    pub async fn pmir_read_back(&self) -> Result<Option<Standing>, ServiceError> {
        let operator = operator()?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        super::standing::read_again(&mut tx).await?;
        let record = self.party_record(EventActionCode::Update, FEED.to_owned(), None);
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(operator, "every tied patient is to be read back");
        drop(conn);
        self.pmir_standing().await
    }

    /// Settles the refused message `message_id` by `decision` for `reason`,
    /// without applying it; a message discarded earlier may still have its
    /// splits lifted.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for no such message,
    /// [`ServiceError::Conflict`] for a message the decision cannot settle,
    /// [`ServiceError::BadRequest`] for an empty or overlong reason,
    /// outside a request naming its operator and for [`Decision::EndClaims`], which
    /// [`Self::pmir_end_claims`] takes, and [`ServiceError`] when the
    /// store or the audit trail refuses.
    pub async fn pmir_settle(
        &self,
        message_id: &str,
        decision: Decision,
        reason: &str,
    ) -> Result<Settled, ServiceError> {
        if decision == Decision::EndClaims {
            return Err(ServiceError::precondition(
                "end-claims ends what was shown with a digest".to_owned(),
            ));
        }
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        to_settle(&mut tx, message_id, decision).await?;
        let lifted = match decision {
            Decision::Discard | Decision::EndClaims => 0,
            Decision::LiftSplits => {
                let holders: Vec<Uuid> = sqlx::query_scalar(
                    "DELETE FROM pmir_suppression WHERE message_id = $1 RETURNING holder_id",
                )
                .bind(message_id)
                .fetch_all(&mut *tx)
                .await
                .map_err(StorageError::from)?;
                let lifted = u64::try_from(holders.len())
                    .map_err(|error| ServiceError::internal("counting the lifted splits", error))?;
                crate::party_binding::grants::caller::store::finish(&mut tx, holders).await?;
                lifted
            }
        };
        close(&mut tx, message_id, decision, &operator, reason).await?;
        let record = self.party_record(
            EventActionCode::Update,
            format!("{OBJECT}:{message_id}"),
            Some(SETTLE),
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(
            message_id,
            operator,
            decision = decision.code(),
            lifted,
            "a refused ITI-93 message is settled"
        );
        Ok(Settled {
            message_id: message_id.to_owned(),
            decision,
            lifted,
            claims_ended: 0,
            claims: Vec::new(),
        })
    }
}

/// Holds that `decision` can settle the message `message_id`, and holds its row.
///
/// # Errors
/// [`ServiceError::NotFound`] for no such message, and [`ServiceError::Conflict`] for one the
/// decision cannot settle.
pub(super) async fn to_settle(
    tx: &mut PgConnection,
    message_id: &str,
    decision: Decision,
) -> Result<(), ServiceError> {
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT state, decision FROM pmir_message WHERE message_id = $1 FOR UPDATE")
            .bind(message_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(StorageError::from)?;
    let (state, settled) = row.ok_or_else(|| missing(message_id))?;
    let lifts_discarded = state == "settled"
        && settled.as_deref() == Some(Decision::Discard.code())
        && decision == Decision::LiftSplits;
    if state == "refused" || lifts_discarded {
        return Ok(());
    }
    Err(ServiceError::conflict(format!(
        "the ITI-93 message {message_id} is {state}: only a refused message is settled, and a \
         discarded one only has its splits lifted"
    )))
}

/// Marks the message `message_id` settled by `decision` of `operator` for `reason`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn close(
    tx: &mut PgConnection,
    message_id: &str,
    decision: Decision,
    operator: &str,
    reason: &str,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_message SET state = 'settled', events = NULL, decision = $2, \
         decided_by = $3, decision_reason = $4, settled_at = now(), \
         leased_by = NULL, leased_until = NULL WHERE message_id = $1",
    )
    .bind(message_id)
    .bind(decision.code())
    .bind(operator)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The prefix of the object id an operator's act on a message is recorded
/// under.
pub const OBJECT: &str = "pmir-message";
/// The prefix of the object id an act on a `PERSON` with closed numbers is recorded under.
pub(super) const OBJECT_CLOSED: &str = "pmir-closed-numbers";
/// What the access record of a reading back names.
const FEED: &str = "pmir-feed";
/// The operation of a list of the refused messages.
const LIST: &str = "admin_pmir_messages_list";
/// The operation of a retry.
const RETRY: &str = "admin_pmir_message_retry";
/// The operation of a settlement.
pub(super) const SETTLE: &str = "admin_pmir_message_settle";

/// The operator of the current request: its committer's subject.
pub(super) fn operator() -> Result<String, ServiceError> {
    crate::versioning::committer::current_committer()
        .map(|committer| committer.subject)
        .filter(|subject| !subject.trim().is_empty())
        .ok_or_else(|| {
            ServiceError::precondition(
                "an act on the patient identity feed names its operator: authenticate the \
                 request, or give the CLI --operator",
            )
        })
}

/// The refusal of a message id the store holds no message of.
fn missing(message_id: &str) -> ServiceError {
    ServiceError::not_found(
        Missing::VersionedObject,
        format!("no ITI-93 message {message_id} is stored"),
    )
}

/// The conflict of a retry of `message_id`, which the message `later` in `state` overtook,
/// with what works its patients in all the same.
fn overtaken(message_id: &str, later: &str, state: &str) -> ServiceError {
    let again = "`ferroehr pmir read-back` reads every patient tied here, and the Registry has \
                 to announce anybody else again";
    let next = match state {
        "refused" => format!(
            "retry {later} first; when it is refused again, {again}: settle {message_id} only \
             after that"
        ),
        "settled" => format!("{again}: settle {message_id} only after that"),
        _ => format!(
            "when {message_id} names somebody else too, have the Registry announce them again; \
             then settle {message_id}"
        ),
    };
    ServiceError::conflict(format!(
        "the ITI-93 message {later}, received after {message_id}, names one of its patients and \
         is {state}: applying {message_id} now could put back what changed since. To go on: {next}"
    ))
}

#[cfg(test)]
mod tests {
    use super::Decision;

    #[test]
    fn a_decision_reads_back_from_its_code() {
        for decision in [Decision::Discard, Decision::LiftSplits, Decision::EndClaims] {
            assert_eq!(Decision::of(decision.code()), Some(decision));
        }
        assert_eq!(Decision::of("apply"), None);
    }
}
