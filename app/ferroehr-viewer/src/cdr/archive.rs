// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR's export as an EHR Extract, and the move of an EHR or a party to
//! and from the CDR's archival tier. An EHR moves back alone.
//!
//! The calls are FerroEHR's extensions `GET message/export/{ehr_id}` and
//! `POST admin/archive/ehrs/restore` and `POST admin/archive/parties` with its
//! `restore`. No ITS-REST operation
//! governs either: FerroEHR's own extensions, which the CDR's served OpenAPI
//! document describes.

use http::{Method, StatusCode};
use laravel::prelude::Enum;
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::parties::PartyKind;
use crate::cdr::{Cdr, CdrError, Credential};

/// Which way a party moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Move {
    /// Into the archival tier (`POST admin/archive/parties`).
    Archive,
    /// Back to the primary tier (its `restore`).
    Restore,
}

/// Whether the viewer archives a party of `kind`.
///
/// A patient whose `PERSON` is archived is not found by name or date of birth
/// (#8224), so nobody would know that the record exists.
#[must_use]
pub fn may_archive(kind: PartyKind) -> bool {
    matches!(
        kind,
        PartyKind::Organisation | PartyKind::Group | PartyKind::Agent
    )
}

/// One move between the CDR's tiers that the viewer asks for.
///
/// None archives an EHR: AQL reads the hot tier alone, so every clinical list
/// of an archived record would say that it holds nothing (#8224).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TierMove {
    /// The content of an EHR back to the primary tier.
    RestoreEhr(Uuid),
    /// A party of the demographic store, by the way it moves.
    Party(Uuid, Move),
}

/// The body of an archive call, which names what it moves.
#[derive(Serialize)]
enum Moved {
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

    /// Makes `step`, which is idempotent at the CDR.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `403` of a user outside the CDR's admin class and the `404` of an id it
    /// does not hold, and the errors of the call.
    pub async fn move_tier(&self, credential: &Credential, step: TierMove) -> Result<(), CdrError> {
        let (path, moved) = match step {
            TierMove::RestoreEhr(ehr) => ("/admin/archive/ehrs/restore", Moved::Ehr([ehr])),
            TierMove::Party(uid, Move::Archive) => ("/admin/archive/parties", Moved::Party([uid])),
            TierMove::Party(uid, Move::Restore) => {
                ("/admin/archive/parties/restore", Moved::Party([uid]))
            }
        };
        let mut request = Request::new(Method::POST, String::from(path));
        request
            .json_body(&moved, None)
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
