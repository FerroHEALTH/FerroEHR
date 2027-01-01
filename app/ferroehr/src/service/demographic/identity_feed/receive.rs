// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The receipt of an ITI-93 Mobile Patient Identity Feed message
//! (PMIR 1.6.0 §2:3.93.4.1): read, stored and acknowledged.
//!
//! The message is read by `ihe_iti::pmir::feed`, of which the
//! resource ids and the business identifiers are kept, and who the patient is
//! under `[pix] demographics`. In one transaction it is stored
//! by its `MessageHeader.id`, and each identifier and record subject it
//! splits off a `PERSON` is entered in `pmir_suppression` and the `PERSON`
//! stamped, so every replica stops resolving it before the response leaves.
//! A redelivered message is acknowledged again and stored once. The response
//! is sent once the message is stored, not once it is applied: PMIR has the
//! Consumer answer when the message is "fully processed" (§2:3.93.4.2.1), and
//! storing it durably with its effect on resolution in force is where
//! FerroEHR's processing of it is complete; applying it as content follows
//! off the request path. That reading is our own design.

use ihe_iti::pmir::error::FeedError;
use ihe_iti::pmir::feed::{Event, Feed, LinkType, PatientIdentity, ResponseId, Unwritable};
use secrecy::ExposeSecret as _;
use sqlx::PgConnection;
use uuid::Uuid;

use super::apply::APPLY_LOCK;
use super::demographics::Demographics;
use super::holders::Holders;
use super::owner::{self, Announced};
use super::plan::{self, Identity};
use super::read_back::RECEIPT_LOCK;
use super::{ChangeKind, FeedEvent, FeedSender, Identifier, left_out, question, waiting};
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// The notification channel a stored message is announced on, which wakes
/// the appliers.
pub(crate) const CHANNEL: &str = "ferroehr_pmir_feed";

/// A message received and stored.
#[derive(Debug)]
pub struct Received {
    /// The Mobile Patient Identity Feed Response (§2:3.93.4.2.2), FHIR JSON.
    pub acknowledgement: Vec<u8>,
    /// Whether this receipt stored the message; `false` for a redelivery.
    pub stored: bool,
}

/// Why a message was not stored.
#[derive(Debug, thiserror::Error)]
pub enum ReceiveError {
    /// The message departs from the PMIR profiles; the body is the
    /// `OperationOutcome` that refuses it.
    #[error("the message is no PMIR feed message")]
    Malformed {
        /// The reader's refusal.
        #[source]
        error: FeedError,
        /// The refusing `OperationOutcome`, FHIR JSON.
        outcome: Vec<u8>,
    },
    /// The response could not be written.
    #[error(transparent)]
    Unwritable(#[from] Unwritable),
    /// The store did not take the message.
    #[error(transparent)]
    Service(#[from] ServiceError),
}

impl From<StorageError> for ReceiveError {
    fn from(error: StorageError) -> Self {
        Self::Service(error.into())
    }
}

impl From<sqlx::Error> for ReceiveError {
    fn from(error: sqlx::Error) -> Self {
        Self::Service(ServiceError::from(StorageError::from(error)))
    }
}

/// The id a `Patient` reference names: the segment after `Patient/`.
fn referenced_id(reference: &str) -> String {
    reference
        .rsplit_once("Patient/")
        .map_or(reference, |(_, id)| id)
        .trim_end_matches('/')
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// What of a `Patient` is kept.
#[derive(Debug, Clone, Copy)]
pub(super) struct Kept<'a> {
    /// The clinical domain, whose identifiers are the pseudonyms.
    domain: Option<&'a str>,
    /// Whether the name, the date of birth and the sex of a patient with a
    /// pseudonym are, `[pix] demographics`.
    demographics: bool,
}

/// The stored form of `identity` reported as `kind`: its id, its
/// identifiers, with those of the clinical domain apart as its pseudonyms, who
/// the patient is where that is `kept`, its `active` and the survivor its
/// `replaced-by` link names.
fn event(kind: ChangeKind, identity: &PatientIdentity, kept: Kept<'_>) -> FeedEvent {
    let id = identity
        .id()
        .map_or_default(|id| id.expose_secret().to_owned());
    let (pseudonyms, identifiers): (Vec<Identifier>, Vec<Identifier>) = identity
        .identifiers()
        .iter()
        // NOTE: PMIR 1.6.0 §2:3.93.4.1.1, `Patient.id` is the Master Patient Identification
        // Domain's identifier; its echo in `Patient.identifier` names the identity, no PERSON.
        .filter(|identifier| identifier.value().expose_secret() != id)
        .filter_map(|identifier| {
            // NOTE: an identifier without a system names no domain, so no patient
            // PERSON carries it under an issuer and nothing resolves by it.
            Some(Identifier {
                system: identifier.system()?.to_owned(),
                value: identifier.value().expose_secret().to_owned(),
            })
        })
        .partition(|identifier| Some(identifier.system.as_str()) == kept.domain);
    let announces = matches!(kind, ChangeKind::Create | ChangeKind::Update);
    let demographics = (kept.demographics && announces && !pseudonyms.is_empty())
        .then(|| Demographics::read(identity.demographics()))
        .flatten();
    FeedEvent {
        kind,
        identifiers,
        pseudonyms,
        questions: Vec::new(),
        demographics,
        id,
        active: identity.active(),
        replaced_by: identity
            .links()
            .iter()
            .find(|link| link.kind() == LinkType::ReplacedBy)
            .map(|link| referenced_id(link.other().expose_secret())),
    }
}

/// The stored form of the changes of `feed`, in history order. The reader
/// holds every created, updated and merged `Patient` to stating `active`,
/// so the state of each is read from the message alone (§2:3.93.4.1.2.4).
fn events(feed: &Feed, kept: Kept<'_>) -> Vec<FeedEvent> {
    feed.events()
        .iter()
        .filter_map(|change| match change {
            Event::Created(identity) => Some(event(ChangeKind::Create, identity, kept)),
            Event::Updated(identity) => Some(event(ChangeKind::Update, identity, kept)),
            Event::Deleted(identity) => Some(event(ChangeKind::Delete, identity, kept)),
            Event::Merged {
                subsumed,
                surviving,
            } => Some(FeedEvent {
                replaced_by: Some(referenced_id(surviving.expose_secret())),
                ..event(ChangeKind::Merge, subsumed, kept)
            }),
            _ => None,
        })
        .collect()
}

/// What the Registry answers for a patient it is asked about (ITI-78).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// Their state, as the change that would announce it.
    Stands(FeedEvent),
    /// It has no such patient in use: none at all, or one replaced or deleted that it
    /// does not say more of, as a Supplier may (PDQm 3.2.0 §2:3.78.4.3.3).
    NotInUse,
    /// Nothing that reads as a state of theirs.
    Unreadable,
}

/// The state `identity` was read back in (ITI-78).
pub(super) fn state(identity: &PatientIdentity, kept: Kept<'_>) -> Answer {
    let read = event(ChangeKind::Update, identity, kept);
    match (identity.active(), &read.replaced_by) {
        (None, _) => Answer::Unreadable,
        (Some(true), _) => Answer::Stands(read),
        (Some(false), Some(_)) => Answer::Stands(FeedEvent {
            kind: ChangeKind::Merge,
            ..read
        }),
        (Some(false), None) => Answer::NotInUse,
    }
}

/// Where a stored message came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// An ITI-93 message.
    Feed,
    /// A state read back from the Registry (ITI-78) that differed.
    ReadBack,
    /// What an administrator approved of what waits.
    Approval,
}

impl Origin {
    /// The code a stored message carries.
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Feed => "feed",
            Self::ReadBack => "read-back",
            Self::Approval => "approval",
        }
    }
}

/// The Registry's `Patient.id`s `events` name, their survivors included,
/// sorted and once each.
pub(super) fn identities(events: &[FeedEvent]) -> Vec<String> {
    let named: std::collections::BTreeSet<&str> = events
        .iter()
        .flat_map(|event| std::iter::once(event.id.as_str()).chain(event.replaced_by.as_deref()))
        .filter(|id| !id.is_empty())
        .collect();
    named.into_iter().map(str::to_owned).collect()
}

/// One identifier or record subject a received message stops resolving.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Split {
    holder: Uuid,
    kind: &'static str,
    namespace: String,
    value: String,
}

impl Split {
    /// The identifier `value` of `namespace` that `holder` carries.
    const fn identifier(holder: Uuid, namespace: String, value: String) -> Self {
        Self {
            holder,
            kind: "identifier",
            namespace,
            value,
        }
    }
}

impl FerroEhrService {
    /// What this service keeps of a `Patient` the Registry states.
    pub(super) fn pmir_kept(&self) -> Kept<'_> {
        Kept {
            domain: self.ehr_index.pseudonym_domain(),
            demographics: self.pmir_demographics.is_some(),
        }
    }

    /// Reads, stores and acknowledges the ITI-93 message `body` of media type
    /// `media` that `sender` posted to the feed route `source`.
    ///
    /// # Errors
    /// [`ReceiveError::Malformed`] for a message the PMIR profiles refuse,
    /// [`ReceiveError::Service`] when the store does not take it, and
    /// [`ReceiveError::Unwritable`] when the response cannot be written.
    pub async fn pmir_receive(
        &self,
        sender: &FeedSender,
        media: Option<&str>,
        body: &[u8],
        source: &str,
    ) -> Result<Received, ReceiveError> {
        let feed = match Feed::read(media, body) {
            Ok(feed) => feed,
            Err(error) => {
                let outcome = ihe_iti::pmir::feed::refusal(&error)?;
                return Err(ReceiveError::Malformed { error, outcome });
            }
        };
        let mut events = events(&feed, self.pmir_kept());
        if let Some(domain) = self.ehr_index.pseudonym_domain() {
            let mut said = question::said(body, domain);
            for event in &mut events {
                event.questions = said.remove(&event.id).unwrap_or_default();
            }
        }
        let stored = self.pmir_store(sender, feed.message_id(), &events).await?;
        if stored && !matches!(self.has_a_question(&identities(&events)).await, Ok(false)) {
            self.settle_doubt_after().await;
        }
        let response = ResponseId::new(&Uuid::now_v7().to_string())
            .map_err(|e| ServiceError::internal("minting the response message id", e))?;
        Ok(Received {
            acknowledgement: feed.acknowledgement(&response, source)?,
            stored,
        })
    }

    /// Stores the message `message_id` that `sender` sent, read into
    /// `events`, and stops what it splits resolving, in one transaction;
    /// `false` when the message was stored before, which changes nothing.
    async fn pmir_store(
        &self,
        sender: &FeedSender,
        message_id: &str,
        events: &[FeedEvent],
    ) -> Result<bool, ReceiveError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        // NOTE: our own design, the storing of a state read back holds this lock alone, so it sees
        // every message that was received while the Registry was asked (#8342).
        sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
            .bind(RECEIPT_LOCK)
            .execute(&mut *tx)
            .await?;
        let stored =
            Self::store_message(&mut tx, sender, (message_id, Origin::Feed), events).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        tracing::info!(
            stored,
            changes = events.len(),
            "an ITI-93 message is received"
        );
        Ok(stored)
    }

    /// Stores the message `message_id` of `origin` with `events` on `tx`, stops
    /// what it splits resolving and wakes the appliers; `false` when it was
    /// stored before.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn store_message(
        tx: &mut PgConnection,
        sender: &FeedSender,
        (message_id, origin): (&str, Origin),
        events: &[FeedEvent],
    ) -> Result<bool, ServiceError> {
        let stored: Option<i64> = sqlx::query_scalar(
            "INSERT INTO pmir_message (message_id, issuer, client_id, events, identities, origin) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (message_id) DO NOTHING \
             RETURNING sequence",
        )
        .bind(message_id)
        .bind(&sender.issuer)
        .bind(&sender.client_id)
        .bind(sqlx::types::Json(events))
        .bind(identities(events))
        .bind(origin.code())
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if stored.is_some() {
            // NOTE: our own design, an apply holds this lock alone, so what a message splits is
            // read from the merges as they stand when it is stored.
            sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
                .bind(APPLY_LOCK)
                .execute(&mut *tx)
                .await
                .map_err(StorageError::from)?;
            Self::withhold_splits(tx, message_id, events).await?;
            sqlx::query("SELECT pg_notify($1, $2)")
                .bind(CHANNEL)
                .bind(message_id)
                .execute(&mut *tx)
                .await
                .map_err(StorageError::from)?;
        }
        Ok(stored.is_some())
    }

    /// Stops what `events` of the message `message_id` split off a `PERSON`
    /// resolving, on `tx`.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn withhold_splits(
        tx: &mut PgConnection,
        message_id: &str,
        events: &[FeedEvent],
    ) -> Result<(), ServiceError> {
        let mut splits = Self::splits(tx, events).await?;
        for held in question::hold(tx, events).await? {
            let declarers = plan::declarers(tx, &held.pseudonym()).await?;
            let astray = plan::declared_astray(tx, &held, &declarers).await?;
            splits.extend(astray.into_iter().map(|holder| Split {
                holder,
                kind: "subject",
                namespace: held.subject.0.clone(),
                value: held.subject.1.clone(),
            }));
        }
        for split in &splits {
            sqlx::query(
                "INSERT INTO pmir_suppression (message_id, holder_id, kind, namespace, value) \
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
            )
            .bind(message_id)
            .bind(split.holder)
            .bind(split.kind)
            .bind(&split.namespace)
            .bind(&split.value)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        }
        left_out::put_in_question(tx, events).await?;
        let holders = splits.iter().map(|split| split.holder).collect();
        crate::party_binding::grants::caller::store::finish(tx, holders).await?;
        Ok(())
    }

    /// The identifiers and record subjects `events` split off a `PERSON`:
    /// those an update or a delete no longer announces, and the record
    /// subjects a standing merge moved when a message about the merged
    /// identity states anything but that merge, its pseudonyms among them
    /// wherever they are declared; and what an undoing leaves with the survivors
    /// (`split_left`). Read on `tx` before the message is applied, so the split holds
    /// from receipt.
    async fn splits(
        tx: &mut PgConnection,
        events: &[FeedEvent],
    ) -> Result<Vec<Split>, ServiceError> {
        let mut splits = Vec::new();
        let unasked = Holders::default();
        let changes = events
            .iter()
            .filter(|event| !matches!(event.kind, ChangeKind::Unanswered | ChangeKind::Approved));
        for event in changes {
            // NOTE: our own design (#8867), a merge that waits is stated again and changes nothing.
            if waiting::is_restated(tx, event).await? {
                continue;
            }
            let known = plan::identity(tx, &event.id).await?;
            let merged_into = known
                .as_ref()
                .and_then(|identity| identity.merged_into.as_ref());
            let restates_merge =
                event.kind == ChangeKind::Merge && event.replaced_by.as_ref() == merged_into;
            if merged_into.is_some()
                && !restates_merge
                && let Some(merge) = plan::standing_merge(tx, &event.id).await?
            {
                for (holder, subjects) in plan::trail(tx, &merge).await?.homes {
                    splits.extend(subjects.into_iter().map(|(namespace, value)| Split {
                        holder,
                        kind: "subject",
                        namespace,
                        value,
                    }));
                }
                for pseudonym in &event.pseudonyms {
                    let holders = plan::declarers(tx, pseudonym).await?;
                    splits.extend(
                        holders
                            .into_iter()
                            .filter(|holder| Some(*holder) != merge.merged_person)
                            .map(|holder| Split {
                                holder,
                                kind: "subject",
                                namespace: pseudonym.system.clone(),
                                value: pseudonym.value.clone(),
                            }),
                    );
                }
                Self::split_lent(tx, event, &merge, &mut splits).await?;
                Self::split_left(tx, event, &merge, &mut splits).await?;
            }
            if merged_into.is_some() {
                continue;
            }
            if let Some(own) = known.as_ref().and_then(|identity| identity.person) {
                let astray = owner::astray(tx, &event.identifiers, own).await?;
                splits.extend(
                    astray
                        .into_iter()
                        .map(|row| Split::identifier(row.holder, row.issuer, row.value)),
                );
            }
            let announced = Announced::by(event, events, &unasked);
            for (person, one_patient) in Self::bound(tx, announced, known.as_ref()).await? {
                if one_patient && event.kind == ChangeKind::Merge {
                    continue;
                }
                let announced: &[Identifier] = match event.kind {
                    _ if !one_patient => &[],
                    ChangeKind::Delete => &[],
                    _ => &event.identifiers,
                };
                for row in plan::unannounced(tx, person, announced).await? {
                    splits.push(Split::identifier(person, row.issuer, row.value));
                }
            }
        }
        splits.sort();
        splits.dedup();
        Ok(splits)
    }

    /// Adds to `splits` what the undoing of `merge` takes off the `PERSON` its
    /// survivor had of the merged identity `event` is about: every identifier it
    /// does not announce, and the record subjects other merges brought there.
    async fn split_lent(
        tx: &mut PgConnection,
        event: &FeedEvent,
        merge: &plan::StandingMerge,
        splits: &mut Vec<Split>,
    ) -> Result<(), ServiceError> {
        let Some(lent) = owner::lent(tx, merge)
            .await?
            .filter(|lent| !lent.to.is_empty())
        else {
            return Ok(());
        };
        let announced: &[Identifier] = match event.kind {
            ChangeKind::Create | ChangeKind::Update => &event.identifiers,
            _ => &[],
        };
        let rows = plan::unannounced(tx, lent.person, announced).await?;
        splits.extend(
            rows.into_iter()
                .map(|row| Split::identifier(lent.person, row.issuer, row.value)),
        );
        splits.extend(lent.brought.into_iter().map(|(namespace, value)| Split {
            holder: lent.person,
            kind: "subject",
            namespace,
            value,
        }));
        Ok(())
    }

    /// Adds to `splits` what the undoing `event` states of `merge` leaves with the
    /// survivors: the identifiers it announces, on every `PERSON` but the merged
    /// identity's own, and, for one without a `PERSON`, the record subjects that came
    /// with it. A Registry may name the merged patient alone.
    async fn split_left(
        tx: &mut PgConnection,
        event: &FeedEvent,
        merge: &plan::StandingMerge,
        splits: &mut Vec<Split>,
    ) -> Result<(), ServiceError> {
        if event.stands_alone() {
            for identifier in &event.identifiers {
                let rows = plan::carried(tx, identifier).await?;
                splits.extend(
                    rows.into_iter()
                        .filter(|row| Some(row.holder) != merge.merged_person)
                        .map(|row| Split::identifier(row.holder, row.issuer, row.value)),
                );
            }
        }
        if merge.merged_person.is_none() {
            for (holder, subjects) in plan::passed_on(tx, &event.id).await? {
                splits.extend(subjects.into_iter().map(|(namespace, value)| Split {
                    holder,
                    kind: "subject",
                    namespace,
                    value,
                }));
            }
        }
        Ok(())
    }

    /// The `PERSON`s the receipt splits identifiers off for the identity `announced`,
    /// each with whether it is of that patient: its binding, or the one that carries one
    /// of its identifiers. One of two patients loses every identifier until an operator
    /// has unbound the other. So does one of nobody that carries an identifier the
    /// message does not explain, until the Registry has said whose that is at the apply.
    /// An identity whose `PERSON` is not known splits nothing here.
    async fn bound(
        tx: &mut PgConnection,
        announced: Announced<'_>,
        known: Option<&Identity>,
    ) -> Result<Vec<(Uuid, bool)>, ServiceError> {
        match owner::resolve(tx, announced, known, None).await {
            Ok(person) => Ok(person.map(|person| (person, true)).into_iter().collect()),
            Err(plan::Resolved::Storage(error)) => Err(error.into()),
            Err(plan::Resolved::Refused(_)) => {
                let closed = match known.and_then(|identity| identity.person) {
                    Some(person) => vec![person],
                    None => owner::doubted(tx, announced).await?,
                };
                Ok(closed.into_iter().map(|person| (person, false)).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::referenced_id;

    #[test]
    fn a_reference_names_the_patient_id() {
        assert_eq!(referenced_id("Patient/abc"), "abc");
        assert_eq!(referenced_id("https://pix.example/fhir/Patient/abc"), "abc");
        assert_eq!(
            referenced_id("https://pix.example/fhir/Patient/abc/_history/2"),
            "abc"
        );
        assert_eq!(referenced_id("abc"), "abc");
    }
}
