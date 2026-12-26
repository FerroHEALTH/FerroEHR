// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about: the head every page of a record shows.
//!
//! The CDR answers it for one EHR to whoever may read that EHR
//! (`GET {extensions}ehr/{ehr_id}/subject`, its own extension), and writes the
//! read to its access log. An administrator also opens pages of a record they
//! may not read, its legal marks and its access log among them. Of such a
//! record the CDR says that it is there where it answers its restriction
//! register (`GET {extensions}admin/restriction`, its own extension), which it
//! answers of a record under a restriction of processing too, and the page
//! names nobody.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::marks::{Register, Restrictions};
use crate::cdr::patients::NameUnknown;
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

/// What a page an administrator opens on a record says of whom it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Apart {
    /// The user may read whom the record is about.
    Known(RecordSubject),
    /// The CDR holds the record and does not tell the user whom it is about.
    Unnamed,
    /// The CDR holds no such record for the user.
    Absent,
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
    /// # Errors
    /// Returns the errors of [`Cdr::record`], its `403` among them for a user
    /// the record's restriction register is refused to.
    pub async fn record_apart(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Apart, CdrError> {
        let forbidden = |error: &CdrError| error.refused() == Some(StatusCode::FORBIDDEN);
        let refused = match self.record(credential, ehr_id).await {
            Ok(Some(about)) => return Ok(Apart::Known(about)),
            Ok(None) => None,
            Err(error) if forbidden(&error) => Some(error),
            Err(error) => return Err(error),
        };
        match self
            .legal_register::<Restrictions>(credential, Register::Restriction, ehr_id)
            .await
        {
            Ok(_) => Ok(Apart::Unnamed),
            Err(error) if forbidden(&error) || error.refused() == Some(StatusCode::NOT_FOUND) => {
                refused.map_or(Ok(Apart::Absent), Err)
            }
            Err(error) => Err(error),
        }
    }
}
