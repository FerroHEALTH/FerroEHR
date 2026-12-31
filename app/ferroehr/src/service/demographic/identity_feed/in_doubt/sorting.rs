// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person sorts the documents of a record two patients can be of (#8847).
//!
//! The Registry gives a pseudonym to one patient as a whole, or says that nobody can tell
//! whose it is. Documents of the other one can stand in the record either way, so a person
//! says of each document whose it is, before the answer, after it, or without one. The
//! latest version is committed as a new `COMPOSITION` in that patient's own record and the
//! one here is deleted, which RM Common IM, Logical Deletion names for "information about a
//! different patient". Both are one transaction, and each audit names the other version.
//!
//! A restriction of processing of either patient does not stand in the way: the document is
//! stored where it belongs, which GDPR Art. 18(2) allows as storage and "for the protection
//! of the rights of another natural or legal person" (`docs/law/eu/gdpr/text.html`). One of
//! a restricted patient stays restricted in both records. No openEHR spec governs the
//! rest: our own design.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use uuid::Uuid;

use super::super::operator::operator;
use super::super::undone::moving::{Barrier, Order};
use super::super::undone::{Decided, Document, Side, VERSIONS, Written, documents, reasoned};
use super::ToDo;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::storage::undone_merge::{begin_move, keep_move, written};
use crate::storage::version_repo::read::VersionAt;
use crate::storage::{ehr_repo, marks, record_doubt};
use crate::system_log::event::EventActionCode;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::change::precondition::ensure_content_writable_tx;
use crate::versioning::change::{Change, Write, WriteEnvelope, commit};
use crate::versioning::object_version_id::object_version_id;
use crate::versioning::restriction::moving;

/// What an access record of an act on a record in doubt names beside the object.
const REGISTER: &str = "record-in-doubt";

/// How the audit of each half of a move begins; the other version follows.
const FROM: &str = "Moved out of a record two patients could be of, from ";
const TO: &str = "Moved out of a record two patients could be of, to ";

/// A record a document can be moved to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnRecord {
    /// The Registry's `Patient.id` of the patient it is of.
    pub patient: String,
    /// The EHR.
    pub ehr_id: EhrId,
}

/// One document of the record.
#[derive(Debug, Clone, Serialize)]
pub struct DoubtfulDocument {
    /// The versioned object.
    pub object_id: Uuid,
    /// Whether it stands deleted now.
    pub deleted: bool,
    /// Its versions, oldest first.
    pub versions: Vec<Written>,
    /// Why it is not moved from here; absent when it can be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_movable: Option<Barrier>,
    /// What a person can do about one that is not moved from here, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what_to_do: Option<&'static str>,
    /// The move of it; absent until somebody moves it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<Decided>,
}

/// A record two patients can be of, with its documents.
#[derive(Debug, Clone, Serialize)]
pub struct SortedRecord {
    /// The record.
    pub ehr_id: EhrId,
    /// What it waits for; absent once it waits for nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_do: Option<ToDo>,
    /// The Registry's `Patient.id`s of the patients it can be of.
    pub patients: Vec<String>,
    /// The other records of those patients, which a document can be moved to.
    pub move_to: Vec<OwnRecord>,
    /// Its documents, a moved or deleted one last.
    pub documents: Vec<DoubtfulDocument>,
    /// Whether there are more versions than an answer names.
    pub truncated: bool,
}

/// A record with the question about it.
struct Asked {
    question: Uuid,
    state: String,
    review: SortedRecord,
}

/// What to do about a document that `barrier` keeps here.
const fn what_to_do(barrier: &Barrier) -> &'static str {
    match barrier {
        Barrier::WrittenByAConnectedSystem { .. } => {
            "Have it moved in the system that wrote it. `even_if_from_a_system` moves it here all \
             the same; a later correction from that system then meets a deleted document."
        }
        Barrier::OfAnotherRelease { .. } => {
            "Write what it says into the patient's record in the form this server writes, then \
             delete it here."
        }
        _ => {
            "Neither patient has another record here. Create the EHR of the patient it is about \
             first, by the number the index gives them."
        }
    }
}

impl FerroEhrService {
    /// The documents of the record `ehr_id`, which two patients can be of, or could be of
    /// before the Registry answered. It is recorded as read.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a record no pseudonym was in question for, and
    /// [`ServiceError`] when a store does not answer.
    pub async fn record_in_doubt(&self, ehr_id: EhrId) -> Result<SortedRecord, ServiceError> {
        let asked = self.asked_about(ehr_id).await?;
        self.emit_mark_access(EventActionCode::Read, ehr_id, None, REGISTER)
            .await?;
        Ok(asked.review)
    }

    /// The latest version of the document `object` of the record `ehr_id`, for the person
    /// who says whose it is; a restriction of processing leaves it readable here alone. It
    /// is recorded as read.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a record no pseudonym was in question for or a
    /// document it does not hold, and [`ServiceError`] when a store does not answer.
    pub async fn document_in_doubt(
        &self,
        ehr_id: EhrId,
        object: Uuid,
    ) -> Result<serde_json::Value, ServiceError> {
        self.asked_about(ehr_id).await?;
        let read = self.read_composition_raw(ehr_id, VoId(object), None);
        let body = moving([ehr_id, ehr_id], read)
            .await?
            .into_value_response()?
            .body;
        self.emit_mark_access(EventActionCode::Read, ehr_id, Some(VoId(object)), REGISTER)
            .await?;
        Ok(body)
    }

    /// Moves documents of the record `ehr_id` into a patient's own record as `order` says.
    /// Every document is checked before the first is moved, and each move is whole or not
    /// made at all.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document, an empty or overlong reason, a record
    /// of neither patient or outside a request naming its operator,
    /// [`ServiceError::NotFound`] for no such record or document, and
    /// [`ServiceError::Conflict`] for a document that is moved or deleted already, is
    /// restricted itself, or has a [`Barrier`].
    pub async fn sort_record_in_doubt(
        &self,
        ehr_id: EhrId,
        order: Order<'_>,
    ) -> Result<SortedRecord, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(order.reason)?;
        if order.objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents to move in `objects`".to_owned(),
            ));
        }
        let asked = self.asked_about(ehr_id).await?;
        let to = destination(&asked.review.move_to, order.to)?;
        let held = marks::restrictions(&self.pool, ehr_id).await?;
        let mut checked = Vec::with_capacity(order.objects.len());
        for object in order.objects.iter().collect::<BTreeSet<_>>() {
            let own = held
                .iter()
                .any(|one| one.vo_id == Some(VoId(*object)) && one.lifted_at.is_none());
            if own {
                return Err(ServiceError::conflict(format!(
                    "{object} has a restriction of its own, which the copy would not have: \
                     lift it first, and set it again where the document goes"
                )));
            }
            checked.push(check(&asked.review, *object, order.even_if_from_a_system)?);
        }
        for (document, despite) in checked {
            let work = self.relocate(
                (asked.question, ehr_id, to),
                document,
                despite.as_deref(),
                (&operator, reason),
            );
            Box::pin(moving([ehr_id, to], work)).await?;
        }
        self.record_in_doubt(ehr_id).await
    }

    /// Ends the doubt about the record `ehr_id`, of which nobody can tell whose it is, once
    /// no document stands in it: the notice, the refusal of a new document and the
    /// restriction it follows.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for an empty or overlong reason or outside a request
    /// naming its operator, [`ServiceError::NotFound`] for no such record, and
    /// [`ServiceError::Conflict`] while the Registry can still answer, a document stands in
    /// it, or somebody ended the doubt before.
    pub async fn record_in_doubt_is_empty(
        &self,
        ehr_id: EhrId,
        reason: &str,
    ) -> Result<SortedRecord, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let asked = self.asked_about(ehr_id).await?;
        if asked.state != "nobody" {
            return Err(ServiceError::conflict(match asked.state.as_str() {
                "emptied" => format!("somebody has ended the doubt about EHR {ehr_id} already"),
                _ => format!(
                    "the index has not said that nobody can tell whose EHR {ehr_id} is: a steward \
                     answers it there"
                ),
            }));
        }
        let left = asked
            .review
            .documents
            .iter()
            .filter(|document| !document.deleted)
            .count();
        if left > 0 || asked.review.truncated {
            return Err(ServiceError::conflict(format!(
                "documents still stand in EHR {ehr_id} ({left} of those listed): move each to the \
                 patient it is about first"
            )));
        }
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let ended = sqlx::query(
            "UPDATE pmir_question SET emptied_at = now(), emptied_by = $2, emptied_reason = $3 \
             WHERE id = $1 AND state = 'nobody' AND emptied_at IS NULL",
        )
        .bind(asked.question)
        .bind(&operator)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if ended.rows_affected() == 0 {
            return Err(ServiceError::conflict(format!(
                "the index or somebody here has said more about EHR {ehr_id} meanwhile: read it again"
            )));
        }
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        tracing::info!("the doubt about a record nobody could place is ended by a person");
        self.settle_records_in_doubt().await?;
        self.record_in_doubt(ehr_id).await
    }

    /// The question about the record `ehr_id`, with its documents.
    async fn asked_about(&self, ehr_id: EhrId) -> Result<Asked, ServiceError> {
        let none = || {
            ServiceError::not_found(
                Missing::Ehr,
                format!("no pseudonym was in question for EHR {ehr_id}"),
            )
        };
        let Some((Some(value), Some(namespace))) =
            ehr_repo::ehr_subject_columns(&self.pool, ehr_id).await?
        else {
            return Err(none());
        };
        let subject = BTreeSet::from([(namespace, value.to_lowercase())]);
        let row = self.questions().await?;
        let row = row
            .into_iter()
            .find(|row| row.is_among(&subject))
            .ok_or_else(none)?;
        let move_to = self.own_records(&row.patients, ehr_id).await?;
        let now = jiff::Timestamp::now();
        let span = (
            jiff_sqlx::Timestamp::from(jiff::Timestamp::UNIX_EPOCH),
            jiff_sqlx::Timestamp::from(now + jiff::SignedDuration::from_hours(24)),
        );
        let mut versions = written(
            &self.pool,
            row.id,
            &[ehr_id],
            span,
            VERSIONS.saturating_add(1),
        )
        .await?;
        let most = usize::try_from(VERSIONS).unwrap_or(usize::MAX);
        let truncated = versions.len() > most;
        versions.truncate(most);
        versions.retain(|version| version.kind == Kind::Composition.as_str());
        let records = BTreeMap::from([(ehr_id, Side::Merged)]);
        let mut found = documents(versions, &records)?;
        self.bar_what_stays(&mut found, move_to.is_empty());
        moving([ehr_id, ehr_id], self.bar_another_release(&mut found)).await?;
        Ok(Asked {
            question: row.id,
            review: SortedRecord {
                ehr_id,
                to_do: row.to_do(),
                move_to,
                documents: found.into_iter().map(DoubtfulDocument::from).collect(),
                truncated,
                patients: row.patients,
            },
            state: row.state,
        })
    }

    /// Notes on each of `documents` that stands here why it is not moved.
    fn bar_what_stays(&self, documents: &mut [Document], nowhere: bool) {
        let own = self.effective_system_id();
        for document in documents.iter_mut().filter(|document| !document.deleted) {
            document.not_movable = if nowhere {
                Some(Barrier::NoOtherRecord)
            } else {
                document
                    .versions
                    .iter()
                    .rev()
                    .find_map(|version| version.connected_system(&own))
                    .map(|system| Barrier::WrittenByAConnectedSystem { system })
            };
        }
    }

    /// The records of `patients` other than `ehr_id`.
    async fn own_records(
        &self,
        patients: &[String],
        ehr_id: EhrId,
    ) -> Result<Vec<OwnRecord>, ServiceError> {
        let known: Vec<(Uuid, String)> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_as(
                "SELECT person_id, pix_id FROM pmir_identity \
                 WHERE pix_id = ANY ($1) AND person_id IS NOT NULL ORDER BY pix_id",
            )
            .bind(patients)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?
        };
        let persons: Vec<Uuid> = known.iter().map(|(person, _)| *person).collect();
        if persons.is_empty() {
            return Ok(Vec::new());
        }
        let of_person: BTreeMap<Uuid, String> = known.into_iter().collect();
        let declared = self.subject_references(&persons).await?;
        let subjects: Vec<EhrSubject> = declared.keys().cloned().collect();
        let mut records: BTreeMap<EhrId, String> = BTreeMap::new();
        for (subject, held) in ehrs_of_subjects(&self.pool, &subjects).await? {
            let patient = declared
                .get(&subject)
                .and_then(|person| of_person.get(person));
            if let Some(patient) = patient.filter(|_| held != ehr_id) {
                records.insert(held, patient.clone());
            }
        }
        Ok(records
            .into_iter()
            .map(|(ehr_id, patient)| OwnRecord { patient, ehr_id })
            .collect())
    }

    /// Commits the latest version of `document` in the EHR `to` and deletes it in `from`,
    /// both or neither.
    async fn relocate(
        &self,
        (question, from, to): (Uuid, EhrId, EhrId),
        document: Uuid,
        despite: Option<&str>,
        by: (&str, &str),
    ) -> Result<(), ServiceError> {
        let object = VoId(document);
        let read = crate::versioning::read::read(
            &self.pool,
            self.spec_profile,
            VersionAt::Current(object),
        )
        .await?
        .filter(|read| read.ehr_id == Some(from))
        .ok_or_else(|| gone(document))?;
        let version = object_version_id(object, &read.creating_system_id, read.tree);
        let mut held = read.canonical;
        held.as_object_mut()
            .ok_or_else(|| gone(document))?
            .remove("uid");
        let body = Body::Canonical(held);
        let template = body.template_id().map(str::to_owned);
        let envelope = WriteEnvelope {
            lifecycle_state: Some(read.lifecycle_state),
            lifecycle_text: read.lifecycle_state_text,
            ..WriteEnvelope::default()
        };
        let reason = by.1;
        let copying =
            self.moving_audit(change_type::CREATION, &format!("{FROM}{version}. {reason}"));
        let copying = self.commit_audit(Some(&copying), change_type::CREATION, "a move")?;
        let signing = self.signing_ctx();
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        for ehr_id in BTreeSet::from([from, to]) {
            ensure_content_writable_tx(&mut tx, ehr_id, false).await?;
        }
        let place = (from, object);
        let target = (to, version.as_str(), despite);
        if begin_move(&mut tx, question, place, target, by)
            .await?
            .is_none()
        {
            return Err(ServiceError::conflict(format!(
                "somebody has moved {document} already, or the record it goes to is gone"
            )));
        }
        let create = Change::create(Kind::Composition, body, template, envelope);
        let copied = commit(&mut tx, Write::new(Some(to), create, copying), &signing).await?;
        let became = copied.version_uid();
        let deleting = self.moving_audit(change_type::DELETED, &format!("{TO}{became}. {reason}"));
        let deleting = self.commit_audit(Some(&deleting), change_type::DELETED, "a move")?;
        let delete = Change::delete(object, Kind::Composition, Some(read.tree));
        let deleted = commit(&mut tx, Write::new(Some(from), delete, deleting), &signing).await?;
        if !keep_move(&mut tx, (question, object), &became, true).await? {
            return Err(gone(document));
        }
        record_doubt::keep_restricted(&mut tx, (from, object), to).await?;
        marks::refresh_restriction_marks(&mut tx, to).await?;
        marks::refresh_restriction_marks(&mut tx, from).await?;
        let records = vec![
            self.mark_record(EventActionCode::Create, to, Some(copied.vo_id), REGISTER),
            self.mark_record(EventActionCode::Delete, from, Some(object), REGISTER),
        ];
        self.commit_act_recorded(tx, records).await?;
        drop(conn);
        self.counted(Some(to), copied).await?;
        self.counted(Some(from), deleted).await?;
        tracing::info!("a document of a record two patients could be of is moved");
        Ok(())
    }
}

impl From<Document> for DoubtfulDocument {
    fn from(document: Document) -> Self {
        Self {
            object_id: document.object_id,
            deleted: document.deleted,
            what_to_do: document.not_movable.as_ref().map(what_to_do),
            not_movable: document.not_movable,
            versions: document.versions,
            decided: document.decided,
        }
    }
}

/// The refusal of a move of `document`, which is not there any more.
fn gone(document: Uuid) -> ServiceError {
    ServiceError::conflict(format!("{document} was moved or deleted meanwhile"))
}

/// The record of `records` a document goes to, which a person names each time: with a
/// default a document could go to the wrong patient without a word.
///
/// # Errors
/// [`ServiceError::BadRequest`] when none is named, or one that is not among them.
fn destination(records: &[OwnRecord], named: Option<Uuid>) -> Result<EhrId, ServiceError> {
    let to = named.map(EhrId).ok_or_else(|| {
        ServiceError::precondition(
            "name the record of the patient the documents are about in `to`".to_owned(),
        )
    })?;
    if records.iter().any(|one| one.ehr_id == to) {
        Ok(to)
    } else {
        Err(ServiceError::precondition(format!(
            "{to} is no other record of one of the patients"
        )))
    }
}

/// The document `object` of `review`, and the connected system that wrote it when it is
/// moved all the same, as `even_if_from_a_system` says.
///
/// # Errors
/// [`ServiceError::NotFound`] when the record has no such document, and
/// [`ServiceError::Conflict`] for one that is deleted or has a [`Barrier`].
fn check(
    review: &SortedRecord,
    object: Uuid,
    even_if_from_a_system: bool,
) -> Result<(Uuid, Option<String>), ServiceError> {
    let document = review
        .documents
        .iter()
        .find(|document| document.object_id == object)
        .ok_or_else(|| {
            ServiceError::not_found(
                Missing::Composition,
                format!("COMPOSITION {object} in EHR {}", review.ehr_id),
            )
        })?;
    if document.deleted {
        return Err(ServiceError::conflict(format!(
            "{object} is moved or deleted already"
        )));
    }
    match &document.not_movable {
        None => Ok((object, None)),
        Some(Barrier::WrittenByAConnectedSystem { system }) if even_if_from_a_system => {
            Ok((object, Some(system.clone())))
        }
        Some(barrier) => Err(ServiceError::conflict(format!(
            "{object} is not moved from here. {}",
            what_to_do(barrier)
        ))),
    }
}
