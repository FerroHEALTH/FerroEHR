// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's two operational-policy registers: the audit category map and
//! the access delay of EHDS Art. 3(3).
//!
//! Each is one JSON document, read with every version it had and replaced
//! whole over the version it was read as
//! (`{extensions}admin/registers/{register}`). The routes are the CDR's own
//! extension, for its admin role alone; no openEHR specification governs them.

use http::{HeaderValue, Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::cdr::{Cdr, CdrError, Credential};

/// One register, by the name its routes carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyRegister {
    /// The EHDS category map every access is classified through.
    AuditCategories,
    /// The delay of the person's own access, EHDS Art. 3(3).
    AccessDelay,
}

impl PolicyRegister {
    /// The register `name` names, `None` for any other name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::AuditCategories, Self::AccessDelay]
            .into_iter()
            .find(|register| register.name() == name)
    }

    /// The name in the register's routes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::AuditCategories => "audit-categories",
            Self::AccessDelay => "access-delay",
        }
    }
}

/// One version of a register.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisterVersion {
    /// Its number; `0` is the default no one committed.
    pub version: u64,
    /// Who committed it, `None` for the default.
    pub committer: Option<String>,
    /// When it was committed, `None` for the default.
    pub committed_at: Option<String>,
    /// The register's whole document.
    pub document: Box<RawValue>,
}

/// Every version of a register, newest first.
#[derive(Debug, Clone, Deserialize)]
struct RegisterHistory {
    versions: Vec<RegisterVersion>,
}

impl Cdr {
    /// Reads every version of `register`, newest first and the default last
    /// (`GET {extensions}admin/registers/{register}/history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `403` of a user outside the CDR's admin role, and the errors of the
    /// call.
    pub async fn policy_register(
        &self,
        credential: &Credential,
        register: PolicyRegister,
    ) -> Result<Vec<RegisterVersion>, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("/admin/registers/{}/history", register.name()),
        );
        // NOTE: ITS-REST 1.1.0 overview Requests_and_responses.md: a service adds its error details,
        // here the role the read needs, to the answer of a request with this preference.
        request
            .header("Prefer", "return=representation")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let history: RegisterHistory = super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(history.versions)
    }

    /// Replaces `register` whole by the JSON text `document`, over the
    /// version `replaces` (`PUT {extensions}admin/registers/{register}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `400` of a document the CDR refuses and the `412` of a version that is
    /// no longer the newest, and the errors of the call.
    pub async fn replace_policy_register(
        &self,
        credential: &Credential,
        register: PolicyRegister,
        replaces: u64,
        document: String,
    ) -> Result<(), CdrError> {
        let mut request =
            Request::new(Method::PUT, format!("/admin/registers/{}", register.name()));
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        request.raw_body(document, Some(HeaderValue::from_static("application/json")));
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}
