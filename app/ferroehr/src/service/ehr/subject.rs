// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The other records of the person a record is about (#8330).
//!
//! A person can have more than one EHR, as after a merge at the patient index
//! (RM EHR IM leaves that to the system), so a lookup by subject names the
//! others: those the caller may read, and of any other nothing. No openEHR spec
//! governs it: our own design.

use uuid::Uuid;

use crate::access_eval::condition::current;
use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::Item;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::storage::subject_persons::is_served_person;

impl FerroEhrService {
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
            is_served_person(&mut conn, person).await?
        };
        if served {
            self.other_ehrs(person, found).await
        } else {
            Ok(Vec::new())
        }
    }

    /// The EHRs beside `found` that a subject reference of `person` names and
    /// the running request may read, in id order, each recorded as a subject
    /// resolution on the access log, and as an override where an emergency
    /// lifted its opt-out.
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
                // NOTE: EHDS Art. 10(2) (`docs/law/eu/ehds/text.html`), naming an EHR over the
                // opt-out of its person is an override, which its own record states.
                self.record_access_opt_out_overrides(&[ehr_id]).await?;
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
        let read = self.ehr_read_ahead(ehr_id).await;
        if read.status_restricted() {
            return Ok(false);
        }
        match read.served(self, ehr_id).await {
            Ok(_) => Ok(true),
            Err(ServiceError::Restricted(_) | ServiceError::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
