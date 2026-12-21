// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's management surface, the CDR's own extension.
//!
//! It serves the full status (`GET {management}status`), the readiness with each indicator's detail
//! (`GET {management}health`) and the build (`GET {management}info`).
//!
//! Each endpoint answers `404` until the deployment opts it in, which the
//! page draws as the refusal it is.

use ferrohealth_health::document::Readiness;
use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The licence in force, as the full status names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Licence {
    /// `licensed` or `none`.
    pub state: String,
    /// The use the licence permits.
    #[serde(default, rename(deserialize = "use"))]
    pub permitted_use: Option<String>,
    /// Whom the licence names.
    #[serde(default)]
    pub licensee: Option<String>,
    /// The last day it is valid.
    #[serde(default, rename(deserialize = "not_after"))]
    pub not_after: Option<String>,
}

/// The deployment posture: the profile and the separations it has not made.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Posture {
    /// `sandbox` or `production`.
    pub profile: String,
    /// The separations not made and not accepted.
    pub gaps: Vec<String>,
    /// The separations not made and accepted by name.
    pub accepted: Vec<String>,
}

/// The support period of the release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Support {
    /// The day the release was cut.
    #[serde(default, rename(deserialize = "release_date"))]
    pub release_date: Option<String>,
    /// The month the commitment to publish fixes ends.
    #[serde(default, rename(deserialize = "support_ends"))]
    pub ends: Option<String>,
    /// `supported`, `ended` or `unreleased`.
    pub status: String,
}

/// The full status document.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullStatus {
    /// The server's release.
    #[serde(rename(deserialize = "server_version"))]
    pub server_version: String,
    /// The ITS-REST release it serves.
    #[serde(rename(deserialize = "openehr_rest_api_version"))]
    pub rest_api_version: String,
    /// When it answered.
    pub timestamp: String,
    /// The licence in force.
    pub licence: Licence,
    /// The deployment posture.
    pub deployment: Posture,
    /// The support period.
    pub support: Support,
}

/// The openEHR specification releases the build serves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    /// ITS-REST.
    #[serde(rename(deserialize = "its_rest"))]
    pub its_rest: String,
    /// AQL.
    pub aql: String,
    /// The Reference Model.
    pub rm: String,
}

/// The build the CDR runs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    /// The release.
    pub version: String,
    /// The commit it was built from.
    #[serde(rename(deserialize = "git_sha"))]
    pub commit: String,
    /// When it was built.
    #[serde(rename(deserialize = "build_date"))]
    pub built: String,
    /// The compiler.
    pub rustc: String,
    /// The specification generation in force.
    #[serde(rename(deserialize = "spec_profile"))]
    pub spec_profile: String,
    /// The specification releases.
    pub spec: Spec,
}

impl Cdr {
    /// Reads the full status document (`GET {management}status`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn full_status(&self, credential: &Credential) -> Result<FullStatus, CdrError> {
        let request = Request::new(Method::GET, String::from("/status"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the build (`GET {management}info`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn build(&self, credential: &Credential) -> Result<Build, CdrError> {
        let request = Request::new(Method::GET, String::from("/info"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the readiness with each indicator's detail
    /// (`GET {management}health`), which answers `503` with the same
    /// document while the CDR is not ready.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `503`, and
    /// the errors of the call.
    pub async fn readiness(&self, credential: &Credential) -> Result<Readiness, CdrError> {
        let request = Request::new(Method::GET, String::from("/health"));
        match self
            .answer(&self.management, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer),
            // NOTE: the client classes every 5xx as a service failure; the 503 of
            // a CDR that is not ready carries the readiness document all the same.
            Err(CdrError::Call {
                source: ClientError::ServiceFailure { status, body, .. },
            }) if status == StatusCode::SERVICE_UNAVAILABLE => {
                serde_json::from_slice(body.raw()).map_err(|_unread| CdrError::Shape)
            }
            Err(error) => Err(error),
        }
    }
}
