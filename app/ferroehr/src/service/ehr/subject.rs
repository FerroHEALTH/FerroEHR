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
//! ([`crate::service::admin::patient_list`]). A subject no `PERSON` stands
//! for answers with no card, and so does one whose `PERSON` is under a
//! restriction of processing (GDPR Art. 18), with nothing that tells the two
//! apart. The answer holds no count and no commit time,
//! since either could tell of data a restriction hides (Regulation (EU)
//! 2025/327, EHDS, Art. 8). It says since when the EHR is archived, which is
//! the same for every reader and names nothing of what was archived (#8224). No
//! openEHR spec governs this read: our own design.
//!
//! A person can have more than one EHR, as after a merge at the patient index
//! (RM EHR IM leaves that to the system), so the answer names the others too
//! (#8330): those the caller may read, and of any other nothing.

use std::fmt;

use uuid::Uuid;

use crate::access_eval::condition::current;
use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::Item;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::party_binding::card::PatientCard;
use crate::service::FerroEhrService;
use crate::service::ehr::object::EhrObject;
use crate::service::ehr::status::SubjectColumns;
use crate::storage::access_projection::EhrSubject;
use crate::storage::ehr_repo::ehr_state;
use crate::storage::patient_list::person_bodies;
use crate::storage::subject_ehrs::ehrs_of_subjects;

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
    /// The subject's card; empty without a `PERSON`.
    pub card: PatientCard,
    /// Since when the EHR is archived, whole or in part, when it is.
    pub archived_at: Option<jiff::Timestamp>,
    /// The other EHRs of the subject's `PERSON` the caller may read, in id
    /// order.
    pub other_ehrs: Vec<EhrId>,
    /// Since when somebody has to decide whose documents of this record are.
    ///
    /// A merge of its subject with another person was undone, and what was written
    /// meanwhile was not looked at yet (#8332). No specification has a mark for it,
    /// so it is our own, and it names nobody.
    pub under_review_since: Option<jiff::Timestamp>,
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
            .field("other_ehrs", &self.other_ehrs.len())
            .field("under_review_since", &self.under_review_since)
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
        let (other_ehrs, under_review_since) = match person {
            Some(person) => (
                self.other_ehrs(person.0, Some(ehr_id)).await?,
                self.under_review_since(person.0).await?,
            ),
            None => (Vec::new(), None),
        };
        Ok(RecordSubject {
            is_queryable: state.is_queryable,
            is_modifiable: state.is_modifiable,
            subject,
            person,
            card,
            archived_at: state.archived_at,
            other_ehrs,
            under_review_since,
        })
    }

    /// The EHRs beside `found` of the person the subject reference `subject`
    /// names, that the running request may read; none for a `PERSON` under a
    /// restriction of processing (GDPR Art. 18), as for none at all.
    ///
    /// # Errors
    /// The failures of the stores, and of the access record of each EHR told.
    pub async fn other_ehrs_of_subject(
        &self,
        subject: &EhrSubject,
        found: Option<EhrId>,
    ) -> Result<Vec<EhrId>, ServiceError> {
        let Some(person) = self.grants.person_of(subject).await? else {
            return Ok(Vec::new());
        };
        let served = {
            let mut conn = acquire(&self.demographic_pool).await?;
            !person_bodies(&mut conn, &[person]).await?.is_empty()
        };
        if served {
            self.other_ehrs(person, found).await
        } else {
            Ok(Vec::new())
        }
    }

    /// The EHRs beside `found` that a subject reference of `person` names and
    /// the running request may read, in id order, each recorded as a subject
    /// resolution on the access log.
    async fn other_ehrs(
        &self,
        person: Uuid,
        found: Option<EhrId>,
    ) -> Result<Vec<EhrId>, ServiceError> {
        let references: Vec<EhrSubject> = self
            .subject_references(&[person])
            .await?
            .into_keys()
            .collect();
        let mut told = Vec::new();
        for (subject, ehr_id) in ehrs_of_subjects(&self.pool, &references).await? {
            if Some(ehr_id) != found && self.may_be_told(ehr_id).await? {
                self.emit_resolution(&subject.namespace, Some(ehr_id), 1)
                    .await?;
                told.push(ehr_id);
            }
        }
        Ok(told)
    }

    /// Whether the running request learns that the EHR `ehr_id` is there: it is
    /// admitted to it, and a read of it answers.
    pub(in crate::service) async fn may_be_told(
        &self,
        ehr_id: EhrId,
    ) -> Result<bool, ServiceError> {
        // NOTE: EHDS Art. 8 (`docs/law/eu/ehds/text.html`), an EHR hidden from the caller leaves
        // no trace in the answer; that it was hidden is noted for the request's access record.
        if self.ehr_hidden_from_lookup(ehr_id).await? {
            return Ok(false);
        }
        if let Some(access) = current() {
            let verdict = self.ehr_verdict(&access, ehr_id).await?;
            if !matches!(verdict.outcome(&Item::Ehr), Outcome::Admit) {
                return Ok(false);
            }
        }
        match self.ehr_read(ehr_id).await {
            Ok(_) => Ok(true),
            Err(ServiceError::Restricted(_) | ServiceError::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
