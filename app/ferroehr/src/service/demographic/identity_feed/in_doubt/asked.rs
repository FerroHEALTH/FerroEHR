// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record two patients can be of, as it is read for whoever sorts it (#8847).
//!
//! The list a person reads ends at a number of versions. What a decision rests on does not:
//! it is asked for the documents the decision names, over every version of theirs, however
//! long the record is. No openEHR spec governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::super::undone::moving::Barrier;
use super::super::undone::{Document, Side, VERSIONS, documents};
use super::Row;
use super::sorting::{DoubtfulDocument, OwnRecord};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::ehr_repo;
use crate::storage::error::StorageError;
use crate::storage::left_behind::{LeftBehind, left_behind};
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::storage::undone_merge::{Wanted, written};
use crate::versioning::Kind;
use crate::versioning::restriction::moving;

/// A record with the question about it and documents of it.
pub(super) struct Asked {
    pub(super) ehr_id: EhrId,
    pub(super) question: Row,
    /// The other records of its patients.
    pub(super) move_to: Vec<OwnRecord>,
    pub(super) documents: Vec<DoubtfulDocument>,
    /// Whether it has more versions than were read.
    pub(super) truncated: bool,
}

/// What to do about a document that `barrier` keeps here.
pub(super) const fn what_to_do(barrier: &Barrier) -> &'static str {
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
    /// The question about the record `ehr_id`.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for a record no pseudonym was in question for, and
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn question_about(&self, ehr_id: EhrId) -> Result<Row, ServiceError> {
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
        self.questions()
            .await?
            .into_iter()
            .find(|row| row.is_among(&subject))
            .ok_or_else(none)
    }

    /// The question about the record `ehr_id`, or one without a patient for a record a moved
    /// document stands in again after a restore, as where a way back was lost (#8908).
    ///
    /// # Errors
    /// As [`Self::question_about`], when neither is so.
    pub(super) async fn question_or_document_back(
        &self,
        ehr_id: EhrId,
    ) -> Result<Row, ServiceError> {
        let none = match self.question_about(ehr_id).await {
            Err(none @ ServiceError::NotFound { .. }) => none,
            asked => return asked,
        };
        if self.came_back_into(ehr_id).await?.is_empty() {
            return Err(none);
        }
        match ehr_repo::ehr_subject_columns(&self.pool, ehr_id).await? {
            Some((Some(value), Some(namespace))) => Ok(Row::unasked(ehr_id, (namespace, value))),
            _ => Err(none),
        }
    }

    /// The question about the record `ehr_id` with its documents `objects`, each with every
    /// version, or with `None` the first of them all, as many as a person is shown.
    ///
    /// # Errors
    /// As [`Self::question_about`].
    pub(super) async fn asked_about(
        &self,
        ehr_id: EhrId,
        objects: Option<&BTreeSet<Uuid>>,
    ) -> Result<Asked, ServiceError> {
        let question = self.question_or_document_back(ehr_id).await?;
        let move_to = self.own_records(&question.patients, ehr_id).await?;
        let now = jiff::Timestamp::now();
        let span = (
            jiff_sqlx::Timestamp::from(jiff::Timestamp::UNIX_EPOCH),
            jiff_sqlx::Timestamp::from(now + jiff::SignedDuration::from_hours(24)),
        );
        let named: Option<Vec<Uuid>> = objects.map(|named| named.iter().copied().collect());
        let wanted = Wanted {
            ehrs: &[ehr_id],
            span,
            kind: Some(Kind::Composition),
            objects: named.as_deref(),
            limit: named.is_none().then(|| VERSIONS.saturating_add(1)),
        };
        let mut versions = written(&self.pool, question.id, wanted).await?;
        let most = usize::try_from(VERSIONS).unwrap_or(usize::MAX);
        let truncated = named.is_none() && versions.len() > most;
        if truncated {
            versions.truncate(most);
        }
        let records = BTreeMap::from([(ehr_id, Side::Merged)]);
        let mut found = documents(versions, &records)?;
        // Of a record no question is about, nobody knows here which patients it can be of.
        let nowhere = move_to.is_empty() && !question.patients.is_empty();
        self.bar_what_stays(&mut found, nowhere);
        self.note_holds(&mut found).await?;
        moving([ehr_id, ehr_id], self.bar_another_release(&mut found)).await?;
        let mut left = left_behind(&self.pool, ehr_id).await?;
        let documents = found.into_iter().map(|document| {
            let left = left.remove(&VoId(document.object_id));
            DoubtfulDocument::of(document, left)
        });
        Ok(Asked {
            ehr_id,
            question,
            move_to,
            documents: documents.collect(),
            truncated,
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
    pub(super) async fn own_records(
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
}

impl DoubtfulDocument {
    fn of(document: Document, left_behind: Option<LeftBehind>) -> Self {
        Self {
            left_behind,
            object_id: document.object_id,
            deleted: document.deleted,
            what_to_do: document.not_movable.as_ref().map(what_to_do),
            not_movable: document.not_movable,
            held_from_patient_until: document.held_from_patient_until,
            versions: document.versions,
            decided: document.decided,
            back_since: None,
            went: None,
        }
    }
}

/// The document `object` of `asked`.
///
/// # Errors
/// [`ServiceError::NotFound`] when the record has none.
pub(super) fn listed(asked: &Asked, object: Uuid) -> Result<&DoubtfulDocument, ServiceError> {
    asked
        .documents
        .iter()
        .find(|document| document.object_id == object)
        .ok_or_else(|| {
            ServiceError::not_found(
                Missing::Composition,
                format!("COMPOSITION {object} in EHR {}", asked.ehr_id),
            )
        })
}
