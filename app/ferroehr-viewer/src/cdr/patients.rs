// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list's reads: a page of EHRs and one subject id.
//!
//! The page holds each subject's name, date of birth and sex (the CDR's
//! `POST {extensions}/admin/patient-list`, its own extension), and the whole
//! subject id of one EHR is read from its `EHR_STATUS` (ITS-REST 1.1.0,
//! `GET /ehr/{ehr_id}/ehr_status`).
//!
//! The search travels in the body, so no name, date of birth or subject id
//! is in a request line. The CDR writes every call to its access log.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// What a page of the list asks the CDR for.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct PatientQuery {
    /// A part of the name, any case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The date of birth, `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birth_date: Option<String>,
    /// A whole subject id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    /// The namespace that issued the subject id, whole; it goes with a subject id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject_namespace: Option<String>,
    /// One EHR.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ehr_id: Option<Uuid>,
    /// Only EHRs whose status is not queryable or not modifiable.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_attention: bool,
    /// Only EHRs with a composition committed at or after this instant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_since: Option<String>,
    /// Only EHRs holding more than this many compositions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compositions_over: Option<u64>,
    /// Only EHRs, and in a search only patients, that are not archived.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub not_archived: bool,
    /// The EHRs of the list before the page.
    pub offset: u32,
    /// The most EHRs the page holds.
    pub limit: u16,
}

impl fmt::Debug for PatientQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatientQuery")
            .field("name", &self.name.is_some())
            .field("birth_date", &self.birth_date.is_some())
            .field("subject_id", &self.subject_id.is_some())
            .field("subject_namespace", &self.subject_namespace)
            .field("ehr_id", &self.ehr_id.is_some())
            .field("needs_attention", &self.needs_attention)
            .field("committed_since", &self.committed_since)
            .field("compositions_over", &self.compositions_over)
            .field("not_archived", &self.not_archived)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .finish()
    }
}

/// Why the CDR shows no name of a subject whose `PERSON` holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameUnknown {
    /// It holds several names, and not exactly one is marked as the legal one.
    Several,
    /// Its name is in parts, and no text holds the whole.
    Parts,
}

/// One EHR of the page, as the CDR answers it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Patient {
    /// The EHR id.
    pub ehr_id: Uuid,
    /// When the EHR was created.
    pub time_created: String,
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
    /// The compositions the EHR holds.
    pub compositions: u64,
    /// The last commit to one of them.
    pub last_committed: Option<String>,
    /// Since when the EHR is archived, whole or in part.
    pub archived_at: Option<String>,
    /// Since when the subject's `PERSON` is archived.
    pub person_archived_at: Option<String>,
}

impl fmt::Debug for Patient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Patient")
            .field("ehr_id", &self.ehr_id)
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PatientList {
    /// The EHRs, newest first.
    pub patients: Vec<Patient>,
    /// The EHRs of the whole list.
    pub total: u64,
}

/// The part of an `EHR_STATUS` that names its subject.
#[derive(Deserialize)]
struct EhrStatus {
    subject: PartySelf,
}

/// `PARTY_SELF`, with its reference when it has one.
#[derive(Deserialize)]
struct PartySelf {
    external_ref: Option<PartyRef>,
}

/// `PARTY_REF`, its id and namespace.
#[derive(Deserialize)]
struct PartyRef {
    id: ObjectId,
    namespace: String,
}

/// The subject an `EHR_STATUS` names: its whole id and the namespace it is
/// an id in.
pub struct Subject {
    /// `PARTY_REF.id.value`.
    pub id: String,
    /// `PARTY_REF.namespace`.
    pub namespace: String,
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subject")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// `OBJECT_ID`, its value alone.
#[derive(Deserialize)]
struct ObjectId {
    value: String,
}

impl Cdr {
    /// Reads the page `query` asks for
    /// (`POST {extensions}/admin/patient-list`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `400` of a search that matches too many patients, and the errors of
    /// the call.
    pub async fn patients(
        &self,
        credential: &Credential,
        query: &PatientQuery,
    ) -> Result<PatientList, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/patient-list"));
        request
            .json_body(query, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the subject of the EHR `ehr_id` from its `EHR_STATUS`, its whole
    /// id and namespace, or `None` when the status names no subject reference.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn subject(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<Subject>, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_status"));
        let status: EhrStatus = self.send(request, credential).await?;
        Ok(status.subject.external_ref.map(|reference| Subject {
            id: reference.id.value,
            namespace: reference.namespace,
        }))
    }
}
