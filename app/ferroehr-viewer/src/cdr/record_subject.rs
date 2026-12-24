// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about: the head every page of a record shows.
//!
//! The CDR answers it for one EHR to whoever may read that EHR
//! (`GET {extensions}ehr/{ehr_id}/subject`, its own extension), and writes the
//! read to its access log. An administrator also opens pages of a record they
//! may not read, its legal marks and its access log among them; the head of
//! those is the record's row of the patient list, which the CDR answers an
//! administrator alone.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::patients::{NameUnknown, Patient, PatientQuery};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The subject of one record, as the CDR answers it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct RecordSubject {
    /// The EHR id.
    pub ehr_id: Uuid,
    /// The current `EHR_STATUS.is_queryable`.
    pub is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    pub is_modifiable: bool,
    /// The subject id, masked to its last characters.
    pub subject_id: Option<String>,
    /// The subject's namespace.
    pub subject_namespace: Option<String>,
    /// The subject's name.
    pub name: Option<String>,
    /// Why the CDR names nobody, when its `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The subject's date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
    /// Since when the EHR is archived, whole or in part, when it is.
    pub archived_at: Option<String>,
}

impl fmt::Debug for RecordSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordSubject")
            .field("ehr_id", &self.ehr_id)
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

impl From<Patient> for RecordSubject {
    fn from(patient: Patient) -> Self {
        Self {
            ehr_id: patient.ehr_id,
            is_queryable: patient.is_queryable,
            is_modifiable: patient.is_modifiable,
            subject_id: patient.subject_id,
            subject_namespace: patient.subject_namespace,
            name: patient.name,
            name_unknown: patient.name_unknown,
            birth_date: patient.birth_date,
            sex: patient.sex,
            archived_at: patient.archived_at,
        }
    }
}

impl Cdr {
    /// Reads whom the EHR `ehr_id` is about, `None` when the CDR holds no such
    /// EHR for the user.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn record(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<RecordSubject>, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/subject"));
        match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer).map(Some),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Reads whom the EHR `ehr_id` is about for a page an administrator opens
    /// on a record they may not read.
    ///
    /// That is its row of the patient list, `None` for a record the list leaves
    /// out. A user the list is refused to gets the answer of [`Cdr::record`].
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::listed`] but its `403`, and those of
    /// [`Cdr::record`].
    pub async fn record_apart(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<RecordSubject>, CdrError> {
        match self.listed(credential, ehr_id).await {
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => {
                self.record(credential, ehr_id).await
            }
            row => row.map(|row| row.map(RecordSubject::from)),
        }
    }

    /// Reads the patient-list row of the EHR `ehr_id`, `None` for a record the
    /// list leaves out.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::patients`].
    pub async fn listed(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<Patient>, CdrError> {
        let query = PatientQuery {
            ehr_id: Some(ehr_id),
            limit: 1,
            ..PatientQuery::default()
        };
        let list = self.patients(credential, &query).await?;
        Ok(list.patients.into_iter().next())
    }
}
