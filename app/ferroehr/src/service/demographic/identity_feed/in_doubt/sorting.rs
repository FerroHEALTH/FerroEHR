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
use crate::origins::DirectOrigin;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::left_behind::{LeftBehind, left_behind};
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
use crate::versioning::origins::of_stored;
use crate::versioning::restriction::moving;

/// What an access record of an act on a record in doubt names beside the object.
pub(super) const REGISTER: &str = "record-in-doubt";

/// The most characters the name and role of whoever decided can have.
const DECIDER_LIMIT: usize = 200;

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

/// An order to move documents out of a record in doubt.
#[derive(Debug, Clone, Copy)]
pub struct Sorted<'a> {
    /// What goes where, and why.
    pub order: Order<'a>,
    /// Who said whose the documents are, by name and role. The operator carries it out.
    pub decided_by: &'a str,
    /// Whether to move one somebody attested or signed all the same.
    pub even_if_signed: bool,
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
    /// What a move leaves with the deleted one; absent once it is deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_behind: Option<LeftBehind>,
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
pub(super) struct Asked {
    pub(super) question: Uuid,
    pub(super) state: String,
    /// Whether the Registry asked it, by its own word.
    pub(super) stated: bool,
    /// Whether it opens for a patient.
    pub(super) held: bool,
    pub(super) review: SortedRecord,
}

/// A move of the document `object`, as [`FerroEhrService::relocate`] makes it.
struct Moving<'a> {
    question: Uuid,
    from: EhrId,
    to: EhrId,
    object: Uuid,
    /// The connected system that wrote it, when a person moves it all the same.
    despite: Option<String>,
    /// For a way back: the version the document became, which it has to stand at still, and
    /// the object it was.
    back: Option<(&'a str, VoId)>,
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
    /// restricted itself, is attested or signed, or has a [`Barrier`].
    pub async fn sort_record_in_doubt(
        &self,
        ehr_id: EhrId,
        sorted: Sorted<'_>,
    ) -> Result<SortedRecord, ServiceError> {
        let order = sorted.order;
        let operator = operator()?;
        let reason = decided(sorted.decided_by, order.reason)?;
        if order.objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents to move in `objects`".to_owned(),
            ));
        }
        let asked = self.asked_about(ehr_id).await?;
        let to = destination(&asked.review.move_to, order.to)?;
        let objects: BTreeSet<Uuid> = order.objects.iter().copied().collect();
        self.has_no_restriction_of_its_own(ehr_id, &objects).await?;
        let mut checked = Vec::with_capacity(objects.len());
        for object in objects {
            checked.push(Moving {
                question: asked.question,
                from: ehr_id,
                to,
                object,
                despite: check(&asked.review, object, &sorted)?,
                back: None,
            });
        }
        for one in checked {
            let work = self.relocate(&one, (&operator, &reason));
            Box::pin(moving([ehr_id, to], work)).await?;
        }
        self.record_in_doubt(ehr_id).await
    }

    /// Moves documents [`Self::sort_record_in_doubt`] moved out of the record `ehr_id` back
    /// into it, for `reason`: each of `objects` as the record lists it, from where it went.
    /// The doubt about a record that was said to be empty begins again.
    ///
    /// The restriction its earlier versions had because of the patient it went to ends, and
    /// the copy there is deleted and keeps the restriction of this record, if it has one.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document, an empty or overlong reason or decider,
    /// or outside a request naming its operator, [`ServiceError::NotFound`] for no such
    /// record or document, and [`ServiceError::Conflict`] for a document that was not moved
    /// from here, or that was changed, attested, deleted, moved or restricted where
    /// it went.
    pub async fn take_back_into_record_in_doubt(
        &self,
        ehr_id: EhrId,
        objects: &[Uuid],
        (decided_by, reason): (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let operator = operator()?;
        let reason = decided(decided_by, reason)?;
        if objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents to take back in `objects`".to_owned(),
            ));
        }
        let asked = self.asked_about(ehr_id).await?;
        let mut checked = Vec::with_capacity(objects.len());
        for object in objects.iter().copied().collect::<BTreeSet<_>>() {
            let (from, became) = went_to(&asked.review, object)?;
            let copy = object_of(became)?;
            self.has_no_restriction_of_its_own(from, &BTreeSet::from([copy]))
                .await?;
            let left = left_behind(&self.pool, from).await?;
            if left.get(&VoId(copy)).is_some_and(LeftBehind::vouched_for) {
                return Err(ServiceError::conflict(format!(
                    "{object} was attested where it went: write it here and delete it there by \
                     hand"
                )));
            }
            checked.push(Moving {
                question: asked.question,
                from,
                to: ehr_id,
                object: copy,
                despite: None,
                back: Some((became, VoId(object))),
            });
        }
        if asked.state == "emptied" {
            self.in_doubt_again(asked.question, ehr_id).await?;
        }
        for one in checked {
            let work = self.relocate(&one, (&operator, &reason));
            Box::pin(moving([one.from, ehr_id], work)).await?;
        }
        self.record_in_doubt(ehr_id).await
    }

    /// Opens the doubt about the record `ehr_id` again, which somebody ended.
    async fn in_doubt_again(&self, question: Uuid, ehr_id: EhrId) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query(
            "UPDATE pmir_question SET emptied_at = NULL, emptied_by = NULL, \
               emptied_reason = NULL WHERE id = $1",
        )
        .bind(question)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        self.settle_records_in_doubt().await
    }

    /// Refuses the move of one of `objects` of `ehr_id` that is restricted itself.
    async fn has_no_restriction_of_its_own(
        &self,
        ehr_id: EhrId,
        objects: &BTreeSet<Uuid>,
    ) -> Result<(), ServiceError> {
        let held = marks::restrictions(&self.pool, ehr_id).await?;
        let own = held
            .iter()
            .filter(|one| one.lifted_at.is_none())
            .find_map(|one| one.vo_id.filter(|vo_id| objects.contains(&vo_id.0)));
        own.map_or(Ok(()), |object| {
            Err(ServiceError::conflict(format!(
                "{} has a restriction of its own, which the copy would not have: lift it \
                 first, and set it again where the document goes",
                object.0
            )))
        })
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
        (decided_by, reason): (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let operator = operator()?;
        let reason = decided(decided_by, reason)?;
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
        .bind(&reason)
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
    pub(super) async fn asked_about(&self, ehr_id: EhrId) -> Result<Asked, ServiceError> {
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
        let mut left = left_behind(&self.pool, ehr_id).await?;
        let documents = found.into_iter().map(|document| {
            let left = left.remove(&VoId(document.object_id));
            DoubtfulDocument::of(document, left)
        });
        Ok(Asked {
            question: row.id,
            stated: row.stated,
            held: row.known.is_some(),
            review: SortedRecord {
                ehr_id,
                to_do: row.to_do(),
                move_to,
                documents: documents.collect(),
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

    /// Commits the latest version of a document in the EHR it goes to and deletes it where
    /// it stands, both or neither. A retention hold and the origin of the data go along.
    async fn relocate(&self, one: &Moving<'_>, by: (&str, &str)) -> Result<(), ServiceError> {
        let (from, to, document) = (one.from, one.to, one.object);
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
        if one.back.is_some_and(|(became, _)| became != version) {
            return Err(ServiceError::conflict(format!(
                "{document} was changed or deleted since it was moved: read what it says now, \
                 write it where it belongs and delete it by hand"
            )));
        }
        let mut held = read.canonical;
        held.as_object_mut()
            .ok_or_else(|| gone(document))?
            .remove("uid");
        self.externalize_stored(Kind::Composition, &mut held)
            .await?;
        let origins = of_stored(read.origins.as_ref(), &held, &read.creating_system_id);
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
        let mut signing = self.signing_ctx();
        if let [origin] = origins.as_slice() {
            signing.direct_origin = DirectOrigin::One(origin.clone());
        }
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        for ehr_id in BTreeSet::from([from, to]) {
            ensure_content_writable_tx(&mut tx, ehr_id, false).await?;
        }
        let place = (from, object);
        let target = (to, version.as_str(), one.despite.as_deref());
        if begin_move(&mut tx, one.question, place, target, by)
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
        if !keep_move(&mut tx, (one.question, object), &became, true).await? {
            return Err(gone(document));
        }
        record_doubt::carry_retention_hold(&mut tx, object, copied.vo_id).await?;
        record_doubt::keep_restricted(&mut tx, (from, object), to).await?;
        if let Some((_, was)) = one.back {
            record_doubt::release(&mut tx, (to, was)).await?;
        }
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

impl DoubtfulDocument {
    fn of(document: Document, left_behind: Option<LeftBehind>) -> Self {
        Self {
            left_behind,
            object_id: document.object_id,
            deleted: document.deleted,
            what_to_do: document.not_movable.as_ref().map(what_to_do),
            not_movable: document.not_movable,
            versions: document.versions,
            decided: document.decided,
        }
    }
}

/// Why something was decided, with who decided it: what the audits and the register say.
///
/// # Errors
/// [`ServiceError::BadRequest`] when either is empty or too long.
pub(super) fn decided(decided_by: &str, reason: &str) -> Result<String, ServiceError> {
    let reason = reasoned(reason)?;
    let decided_by = decided_by.trim();
    if decided_by.is_empty() || decided_by.chars().count() > DECIDER_LIMIT {
        return Err(ServiceError::precondition(format!(
            "name in `decided_by` who said whose the documents are, by name and role, in 1 to \
             {DECIDER_LIMIT} characters"
        )));
    }
    Ok(format!("Decided by {decided_by}. {reason}"))
}

/// The EHR and the version the document `object` of `review` was moved to.
///
/// # Errors
/// [`ServiceError::NotFound`] when the record has no such document, and
/// [`ServiceError::Conflict`] when it was not moved from there.
fn went_to(review: &SortedRecord, object: Uuid) -> Result<(EhrId, &str), ServiceError> {
    listed(review, object)?
        .decided
        .as_ref()
        .filter(|decided| !decided.unfinished)
        .and_then(|decided| Some((EhrId(decided.to_ehr_id?), decided.moved_to.as_deref()?)))
        .filter(|(to, _)| *to != review.ehr_id)
        .ok_or_else(|| {
            ServiceError::conflict(format!(
                "{object} was not moved from here, so it is not taken back"
            ))
        })
}

/// The object the version `uid` is of.
fn object_of(uid: &str) -> Result<Uuid, ServiceError> {
    uid.split("::")
        .next()
        .unwrap_or(uid)
        .parse()
        .map_err(|error| ServiceError::internal("read the version a document became", error))
}

/// The document `object` of `review`.
///
/// # Errors
/// [`ServiceError::NotFound`] when the record has none.
fn listed(review: &SortedRecord, object: Uuid) -> Result<&DoubtfulDocument, ServiceError> {
    review
        .documents
        .iter()
        .find(|document| document.object_id == object)
        .ok_or_else(|| {
            ServiceError::not_found(
                Missing::Composition,
                format!("COMPOSITION {object} in EHR {}", review.ehr_id),
            )
        })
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

/// The connected system that wrote the document `object` of `review`, when it is moved all
/// the same, as `sorted` says.
///
/// # Errors
/// [`ServiceError::NotFound`] when the record has no such document, and
/// [`ServiceError::Conflict`] for one that is deleted, has a [`Barrier`], or is attested or
/// signed without a word that it is moved all the same.
fn check(
    review: &SortedRecord,
    object: Uuid,
    sorted: &Sorted<'_>,
) -> Result<Option<String>, ServiceError> {
    let document = listed(review, object)?;
    if document.deleted {
        return Err(ServiceError::conflict(format!(
            "{object} is moved or deleted already"
        )));
    }
    let vouched_for = document
        .left_behind
        .as_ref()
        .is_some_and(LeftBehind::vouched_for);
    if vouched_for && !sorted.even_if_signed {
        return Err(ServiceError::conflict(format!(
            "{object} is attested or signed, and the copy is neither: `left_behind` says what \
             stays here. `even_if_signed` moves it all the same"
        )));
    }
    match &document.not_movable {
        None => Ok(None),
        Some(Barrier::WrittenByAConnectedSystem { system })
            if sorted.order.even_if_from_a_system =>
        {
            Ok(Some(system.clone()))
        }
        Some(barrier) => Err(ServiceError::conflict(format!(
            "{object} is not moved from here. {}",
            what_to_do(barrier)
        ))),
    }
}
