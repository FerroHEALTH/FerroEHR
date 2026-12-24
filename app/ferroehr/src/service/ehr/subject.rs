// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about: the subject its `EHR_STATUS` names, with the name,
//! date of birth and sex of the subject's `PERSON` (#8277).
//!
//! A caller who may read a record has to see whose it is, and neither route
//! that names a patient admits them: the Demographic API opens every party,
//! and the patient list every record. This read is of one EHR. It is decided
//! as the `EHR_STATUS` it reads first is, and the card follows that decision.
//!
//! The status is read in the clinical store and the `PERSON` in the party
//! store, one after the other, as the patient list reads them
//! ([`crate::service::admin::patient_list`]). A subject no `PERSON` of the
//! patient template stands for answers with no card, and so does one whose
//! `PERSON` is under a restriction of processing (GDPR Art. 18), with nothing
//! that tells the two apart. The answer holds no count and no commit time,
//! since either could tell of data a restriction hides (Regulation (EU)
//! 2025/327, EHDS, Art. 8). It says since when the EHR is archived, which is
//! the same for every reader and names nothing of what was archived (#8224). No
//! openEHR spec governs this read: our own design.

use std::fmt;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::party_binding::card::PatientCard;
use crate::service::FerroEhrService;
use crate::service::ehr::object::EhrObject;
use crate::service::ehr::status::SubjectColumns;
use crate::storage::access_projection::EhrSubject;
use crate::storage::ehr_repo::ehr_state;

/// Whom a record is about, and whether it is queryable and modifiable.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordSubject {
    /// The `EHR_STATUS.is_queryable` in force.
    pub is_queryable: bool,
    /// The `EHR_STATUS.is_modifiable` in force.
    pub is_modifiable: bool,
    /// The subject, when the status names one.
    pub subject: Option<EhrSubject>,
    /// The subject's `PERSON`, when the party store holds it.
    pub person: Option<VoId>,
    /// The subject's card; empty without a `PERSON` of the patient template.
    pub card: PatientCard,
    /// Since when the EHR is archived, whole or in part, when it is.
    pub archived_at: Option<jiff::Timestamp>,
}

impl fmt::Debug for RecordSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordSubject")
            .field("is_queryable", &self.is_queryable)
            .field("is_modifiable", &self.is_modifiable)
            .field("subject", &self.subject.is_some())
            .field("person", &self.person.is_some())
            .field("card", &self.card)
            .field("archived_at", &self.archived_at)
            .finish()
    }
}

impl FerroEhrService {
    /// Whom the EHR `ehr_id` is about, for a caller who may read its
    /// `EHR_STATUS`.
    ///
    /// # Errors
    /// The errors of the `EHR_STATUS` read ([`Self::ehr_object`]), its refusals
    /// and the `404` of an EHR that is not there among them, and the failures
    /// of the party store.
    pub async fn record_subject(&self, ehr_id: EhrId) -> Result<RecordSubject, ServiceError> {
        let status = self.ehr_object(ehr_id, EhrObject::Status, None).await?;
        let subject = SubjectColumns::of_canonical(&status.body).subject();
        let state = ehr_state(&self.pool, ehr_id)
            .await?
            .ok_or_else(|| ServiceError::not_found(Missing::Ehr, "no EHR with this id"))?;
        let subjects: Vec<(EhrId, EhrSubject)> = subject
            .iter()
            .map(|subject| (ehr_id, subject.clone()))
            .collect();
        let (person, card, _) = self
            .subject_persons(&subjects)
            .await?
            .remove(&ehr_id)
            .unwrap_or_default();
        Ok(RecordSubject {
            is_queryable: state.is_queryable,
            is_modifiable: state.is_modifiable,
            subject,
            person,
            card,
            archived_at: state.archived_at,
        })
    }
}
