// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's `EHR` and its `EHR_STATUS`: the reads of the status, its
//! revision history and the EHR it belongs to, and the write of a new
//! version of the status.
//!
//! ITS-REST 1.1.0 EHR API: `GET {api}ehr/{ehr_id}` answers the `EHR`,
//! `GET {api}ehr/{ehr_id}/ehr_status` the current `EHR_STATUS`,
//! `.../versioned_ehr_status/revision_history` its `REVISION_HISTORY`, and
//! `PUT {api}ehr/{ehr_id}/ehr_status` commits a new version with `If-Match`
//! the version it replaces.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::ehr::ehr::Ehr;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::VersionLifecycleState;
use uuid::Uuid;

use crate::cdr::lifecycle::{VERSION, version_header};
use crate::cdr::{Cdr, CdrError, Credential};

/// The header that carries a write's `AUDIT_DETAILS` (ITS-REST 1.1.0
/// overview, "openehr-version and openehr-audit-details").
pub const AUDIT_DETAILS: &str = "openehr-audit-details";

/// Why a reason cannot travel in the `openehr-audit-details` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a reason travels as visible ASCII without a double quote")]
pub struct UnsendableReason;

/// The `openehr-audit-details` value of a write of the change type `code`
/// (openEHR terminology, group "audit change type") with `reason` as its
/// description.
///
/// # Errors
/// Returns [`UnsendableReason`] when `reason` holds a double quote, which
/// would end the quoted value, or a character outside visible ASCII and the
/// space, which no header value carries as text (RFC 9110 §5.5).
pub fn audit_details(code: &str, reason: &str) -> Result<String, UnsendableReason> {
    if reason.chars().all(|c| c == ' ' || c.is_ascii_graphic()) && !reason.contains('"') {
        Ok(format!(
            "change_type.code_string=\"{code}\",description.value=\"{reason}\""
        ))
    } else {
        Err(UnsendableReason)
    }
}

/// The openEHR terminology's "modification" change type, a change to the
/// content of a version.
pub const MODIFICATION: &str = "251";

/// The `PUT` to `path` that commits `body` as the version after `replaces`.
///
/// It is committed in the lifecycle state `state`, `audit` travels as its
/// `openehr-audit-details`, and no representation is asked for (ITS-REST 1.1.0 overview, "If-Match and accidental
/// overwrites").
///
/// # Errors
/// Returns [`CdrError::Call`] when a header value or the body cannot be
/// written.
pub fn version_put(
    path: String,
    replaces: &str,
    body: &impl serde::Serialize,
    state: VersionLifecycleState,
    audit: &str,
) -> Result<Request, CdrError> {
    let mut request = Request::new(Method::PUT, path);
    request
        .header("If-Match", &format!("\"{replaces}\""))
        .and_then(|()| request.header("Prefer", "return=minimal"))
        .and_then(|()| request.header(VERSION, &version_header(state)))
        .and_then(|()| request.header(AUDIT_DETAILS, audit))
        .and_then(|()| request.json_body(body, None))
        .map_err(|source: ClientError| CdrError::Call { source })?;
    Ok(request)
}

impl Cdr {
    /// Reads the EHR `ehr_id` (`GET {api}ehr/{ehr_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of an
    /// EHR the CDR does not hold among them, and the errors of the call.
    pub async fn ehr(&self, credential: &Credential, ehr_id: Uuid) -> Result<Ehr, CdrError> {
        self.send(
            Request::new(Method::GET, format!("/ehr/{ehr_id}")),
            credential,
        )
        .await
    }

    /// Reads the current `EHR_STATUS` of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/ehr_status`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_status(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<EhrStatus, CdrError> {
        self.send(
            Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_status")),
            credential,
        )
        .await
    }

    /// Reads the revision history of the `EHR_STATUS` of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/versioned_ehr_status/revision_history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_status_history(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        self.send(
            Request::new(
                Method::GET,
                format!("/ehr/{ehr_id}/versioned_ehr_status/revision_history"),
            ),
            credential,
        )
        .await
    }

    /// Commits `status` as the new version of the `EHR_STATUS` of an EHR.
    ///
    /// It replaces the version `replaces` of the EHR `ehr_id`, in the lifecycle
    /// state `state` and with `audit` as its `openehr-audit-details`
    /// (`PUT {api}ehr/{ehr_id}/ehr_status`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, the `412` of a
    /// version that is no longer the latest among them, and the errors of the
    /// call.
    pub async fn update_ehr_status(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        replaces: &str,
        status: &EhrStatus,
        state: VersionLifecycleState,
        audit: &str,
    ) -> Result<(), CdrError> {
        let request = version_put(
            format!("/ehr/{ehr_id}/ehr_status"),
            replaces,
            status,
            state,
            audit,
        )?;
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::{MODIFICATION, UnsendableReason, audit_details};

    #[test]
    fn a_reason_travels_quoted_beside_its_change_type() {
        assert_eq!(
            audit_details(
                MODIFICATION,
                "Data repair finished, record back in queries."
            ),
            Ok(String::from(
                "change_type.code_string=\"251\",description.value=\"Data repair finished, record back in queries.\""
            ))
        );
    }

    #[test]
    fn a_reason_with_a_quote_or_outside_ascii_is_refused() {
        for reason in ["said \"no\"", "line\nbreak", "geëvalueerd"] {
            assert_eq!(
                audit_details(MODIFICATION, reason),
                Err(UnsendableReason),
                "{reason}"
            );
        }
    }
}
