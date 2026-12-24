// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's access policy: every committed version of the `ACCESS_POLICY`
//! of the draft access control package, newest first
//! (`GET {extensions}admin/access_policy/history`).
//!
//! The resource is the CDR's own extension; no openEHR specification governs
//! it: our own design.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;

use crate::cdr::{Cdr, CdrError, Credential};

impl Cdr {
    /// Reads every version of the access policy, newest first, each with its
    /// commit audit; empty while none is committed.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `403` of a user outside the CDR's admin role, and the errors of the
    /// call.
    pub async fn access_policy_history(
        &self,
        credential: &Credential,
    ) -> Result<Vec<OriginalVersion<AccessPolicy>>, CdrError> {
        let request = super::detailed(Request::new(
            Method::GET,
            String::from("/admin/access_policy/history"),
        ))?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Commits `policy` as the version after `replaces`, the one it was
    /// changed from (`PUT {extensions}admin/access_policy`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`: the `412` of a
    /// version that is no longer the newest, the `403` of a user without the
    /// policy grant to write it and the `422` of a policy the CDR refuses
    /// among them, and the errors of the call.
    pub async fn commit_access_policy(
        &self,
        credential: &Credential,
        replaces: &str,
        policy: &AccessPolicy,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, String::from("/admin/access_policy"));
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.json_body(policy, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}
