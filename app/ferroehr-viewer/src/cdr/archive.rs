// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR's export as an EHR Extract, and the move of an EHR or a party to
//! and from the CDR's archival tier.
//!
//! The calls are FerroEHR's extensions `GET message/export/{ehr_id}` and
//! `POST admin/archive/ehrs` and `POST admin/archive/parties`, each with its
//! `restore`. No ITS-REST operation
//! governs either: FerroEHR's own extensions, which the CDR's served OpenAPI
//! document describes.

use http::{Method, StatusCode};
use laravel::prelude::Enum;
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// Which way an EHR or a party moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Move {
    /// Into the archival tier (`POST admin/archive/{ehrs|parties}`).
    Archive,
    /// Back to the primary tier (its `restore`).
    Restore,
}

/// What an archive call moves, as its body names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Moved {
    /// An EHR.
    #[serde(rename = "ehr_ids")]
    Ehr([Uuid; 1]),
    /// A party.
    #[serde(rename = "party_ids")]
    Party([Uuid; 1]),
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

    /// Moves `moved` by `way`, which is idempotent at the CDR.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `403` of a user outside the CDR's admin class and the `404` of an id it
    /// does not hold, and the errors of the call.
    pub async fn move_tier(
        &self,
        credential: &Credential,
        moved: Moved,
        way: Move,
    ) -> Result<(), CdrError> {
        let path = match (moved, way) {
            (Moved::Ehr(_), Move::Archive) => "/admin/archive/ehrs",
            (Moved::Ehr(_), Move::Restore) => "/admin/archive/ehrs/restore",
            (Moved::Party(_), Move::Archive) => "/admin/archive/parties",
            (Moved::Party(_), Move::Restore) => "/admin/archive/parties/restore",
        };
        let mut request = Request::new(Method::POST, String::from(path));
        request
            .json_body(&moved, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(
                &self.extensions,
                request,
                credential,
                StatusCode::NO_CONTENT,
            )
            .await;
        // A move that got no answer may have been made all the same.
        if let Moved::Ehr([ehr_id]) = moved {
            self.archived.forget(ehr_id);
        }
        answer.map(drop)
    }
}
