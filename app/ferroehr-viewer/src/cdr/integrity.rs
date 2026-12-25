// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's storage integrity sweep.
//!
//! `POST {ext}admin/integrity/verify` compares every stored version's
//! materialized body with the node rows the query engine reads, for the
//! whole repository or one EHR. It is read as it runs ([`crate::cdr::work`]): a
//! line for each mismatch, how far it is after each page, and its counts at
//! the end. A finding is no failed call. The sweep ends when its answer is
//! dropped.

use http::Method;
use openehr_its::rest::client::Request;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::work::{Stepped, Work};
use crate::cdr::{Cdr, CdrError, Credential, Failure};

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

/// The counts of a sweep that reached its end.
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
    /// How long the sweep took, in milliseconds.
    #[serde(rename(deserialize = "elapsed_ms"))]
    pub elapsed_ms: u64,
}

/// One line of the sweep, as the CDR's served `OpenAPI` document describes
/// it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    /// A version whose two copies disagree.
    Mismatch(Mismatch),
    /// How far the sweep is.
    Progress {
        versions_checked: u64,
        mismatch_count: u64,
    },
    /// The sweep reached its end.
    Summary(Report),
    /// The sweep stopped before its end; the CDR's log says why.
    Error {},
}

/// One step of a sweep, as the page draws it. The last three end it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum Step {
    /// The sweep goes on.
    Running {
        /// The stored versions read.
        checked: u64,
        /// The mismatches found.
        mismatch_count: u64,
    },
    /// A version whose two copies disagree.
    Mismatch {
        /// The version.
        found: Mismatch,
    },
    /// The sweep reached its end.
    Read {
        /// Its counts.
        value: Report,
    },
    /// The CDR did not begin the sweep.
    Failed {
        /// How it failed.
        failure: Failure,
    },
    /// The sweep stopped, or its answer was cut off, so it says nothing of the
    /// versions it did not reach.
    Stopped,
}

impl Stepped for Step {
    fn read(line: &[u8]) -> Result<Self, serde_json::Error> {
        Ok(match serde_json::from_slice(line)? {
            Line::Mismatch(found) => Self::Mismatch { found },
            Line::Progress {
                versions_checked,
                mismatch_count,
            } => Self::Running {
                checked: versions_checked,
                mismatch_count,
            },
            Line::Summary(report) => Self::Read { value: report },
            Line::Error {} => {
                tracing::warn!("the CDR stopped the integrity sweep before its end");
                Self::Stopped
            }
        })
    }

    fn goes_on(&self) -> bool {
        matches!(self, Self::Running { .. } | Self::Mismatch { .. })
    }

    fn refused(failure: Failure) -> Self {
        Self::Failed { failure }
    }

    fn cut_off(_failure: Failure) -> Self {
        Self::Stopped
    }
}

impl Cdr {
    /// Starts the integrity sweep over every stored version, or over `ehr`'s,
    /// and returns it to read step by step.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a `200` that is no stream, and the errors of the
    /// call.
    pub async fn verify_integrity(
        &self,
        credential: &Credential,
        ehr: Option<Uuid>,
    ) -> Result<Work<Step>, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/integrity/verify"));
        if let Some(ehr) = ehr {
            request.query("ehr_id", ehr);
        }
        self.begin(credential, request).await
    }
}
