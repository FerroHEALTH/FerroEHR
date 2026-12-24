// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the signed-in user's role and scopes reach, as the CDR tells them.
//!
//! The viewer offers no page and no form that always ends in a refusal, and
//! it works nothing out from the token: the CDR answers it at
//! `GET {extensions}access/reach`. The answer rests on no record, so what the
//! viewer leaves out says nothing of one (Regulation (EU) 2025/327, EHDS, Art.
//! 8). Each request is still the CDR's to decide. No openEHR specification
//! governs it: our own design.

use http::Method;
use openehr_its::rest::client::Request;
use serde::{Deserialize, Serialize};

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// What the user reaches.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each member is one independent answer of the CDR, not a state"
)]
pub struct Reach {
    /// The user reads clinical data at all.
    pub records: bool,
    /// The user reaches the ADMIN API.
    pub administrator: bool,
    /// The user reads an access log.
    pub access_log: bool,
    /// The user reaches the Demographic API.
    pub parties: bool,
    /// The user stores templates and archetypes.
    pub definitions: bool,
    /// The templates the access policy keeps the user from writing.
    pub barred_templates: Vec<String>,
}

impl Cdr {
    /// Reads what the user reaches (`GET {extensions}access/reach`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn reach(&self, credential: &Credential) -> Result<Reach, CdrError> {
        let request = Request::new(Method::GET, String::from("/access/reach"));
        decode(
            &self
                .answer(&self.extensions, request, credential, http::StatusCode::OK)
                .await?,
        )
    }

    /// What the user reaches, `None` when it could not be read; the viewer
    /// then offers everything and the CDR's refusals are drawn. A failure is
    /// logged by its kind and status.
    pub async fn known_reach(&self, credential: &Credential) -> Option<Reach> {
        match self.reach(credential).await {
            Ok(reach) => Some(reach),
            Err(error) => {
                let failure = error.failure();
                tracing::debug!(kind = ?failure.kind, status = ?failure.status, "what the user reaches did not read");
                None
            }
        }
    }
}
