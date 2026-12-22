// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR's export as an EHR Extract and its move to and from the CDR's
//! archival tier.
//!
//! The calls are FerroEHR's extensions `GET message/export/{ehr_id}` and
//! `POST admin/archive/ehrs` with its `restore`. No ITS-REST operation
//! governs either: FerroEHR's own extensions, which the CDR's served OpenAPI
//! document describes.

use http::{Method, StatusCode};
use laravel::prelude::Enum;
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// Which way an archive call moves the EHRs it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Move {
    /// Into the archival tier (`POST admin/archive/ehrs`).
    Archive,
    /// Back to the primary tier (`POST admin/archive/ehrs/restore`).
    Restore,
}

/// The body both archive calls take.
#[derive(Debug, Serialize)]
struct EhrIds {
    /// The EHRs moved.
    ehr_ids: [Uuid; 1],
}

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

    /// Moves the EHR `ehr_id` into the archival tier or back, by `way`; both
    /// are idempotent at the CDR.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `403` of a user outside the CDR's admin class and the `404` of an EHR
    /// it does not hold, and the errors of the call.
    pub async fn move_ehr(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        way: Move,
    ) -> Result<(), CdrError> {
        let path = match way {
            Move::Archive => "/admin/archive/ehrs",
            Move::Restore => "/admin/archive/ehrs/restore",
        };
        let mut request = Request::new(Method::POST, String::from(path));
        request
            .json_body(&EhrIds { ehr_ids: [ehr_id] }, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }
}
