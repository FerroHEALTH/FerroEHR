// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's storage integrity sweep.
//!
//! `POST {ext}admin/integrity/verify` compares every stored version's
//! materialized body with the node rows the query engine reads, for the
//! whole repository or one EHR, and answers its report. A finding is a
//! `200` with mismatches, never a failed call.

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// One version whose two copies disagree.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mismatch {
    /// The versioned object's id.
    #[serde(rename(deserialize = "vo_id"))]
    pub object: Uuid,
    /// The version's ordinal within its object.
    #[serde(rename(deserialize = "sys_version"))]
    pub version: u32,
    /// The versioned object's kind.
    pub kind: String,
    /// What disagrees.
    pub defect: String,
}

/// The sweep's report.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// The stored versions read.
    #[serde(rename(deserialize = "versions_checked"))]
    pub checked: u64,
    /// The versions that carry a body.
    #[serde(rename(deserialize = "versions_with_body"))]
    pub with_body: u64,
    /// The mismatches found.
    #[serde(rename(deserialize = "mismatch_count"))]
    pub mismatch_count: u64,
    /// The mismatches, up to the CDR's cap.
    pub mismatches: Vec<Mismatch>,
    /// Whether the cap cut the list.
    pub truncated: bool,
    /// How long the sweep took, in milliseconds.
    #[serde(rename(deserialize = "elapsed_ms"))]
    pub elapsed_ms: u64,
}

impl Cdr {
    /// Runs the integrity sweep over every stored version, or over `ehr`'s.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn verify_integrity(
        &self,
        credential: &Credential,
        ehr: Option<Uuid>,
    ) -> Result<Report, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/integrity/verify"));
        if let Some(ehr) = ehr {
            request.query("ehr_id", ehr);
        }
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
