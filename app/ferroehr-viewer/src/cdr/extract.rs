// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR's export as an EHR Extract.
//!
//! The call is FerroEHR's extension `GET message/export/{ehr_id}`. No ITS-REST
//! operation governs it: the CDR's served OpenAPI document describes it.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

impl Cdr {
    /// Reads the EHR `ehr_id` as one canonical `EXTRACT` of every versioned
    /// object it holds, latest versions only, as its JSON text
    /// (`GET {extensions}message/export/{ehr_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an EHR the CDR does not hold, [`CdrError::Shape`] for a body
    /// that is no UTF-8 text, and the errors of the call.
    pub async fn export_ehr(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<String, CdrError> {
        let mut request = Request::new(Method::GET, format!("/message/export/{ehr_id}"));
        request
            .header("accept", "application/json")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await?;
        String::from_utf8(answer.body().to_vec())
            .ok()
            .ok_or(CdrError::Shape)
    }
}
