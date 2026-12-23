// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The retention page's reads: the CDR's retention register and the EHRs
//! whose period has run.
//!
//! Both are the CDR's own extension (`GET {extensions}admin/retention/policy`
//! and `GET {extensions}admin/retention/due`). The due list is a list, never
//! a disposal: the CDR deletes no clinical content on a timer, and acting on
//! a row is the controller's decision.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// The most due rows the page reads.
pub const DUE_LIMIT: u16 = 100;

/// What a period is measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// The record's last commit.
    LastCommit,
    /// The subject's death.
    Death,
    /// The subject's coming of age.
    Majority,
}

/// One period of the register.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Declared {
    /// The content kind the period applies to.
    pub kind: String,
    /// The ISO 3166-1 alpha-2 jurisdiction whose rule it is.
    pub jurisdiction: String,
    /// The period, as the CDR renders it (`20 years`).
    pub period: String,
    /// What the period is measured from.
    pub anchor: Anchor,
    /// The legal citation the period rests on.
    pub source: String,
    /// The EHDS priority category the period is keyed on, if any.
    pub category: Option<String>,
    /// The registered origin the period is keyed on, if any.
    pub origin: Option<String>,
}

/// The register.
#[derive(Debug, Deserialize)]
pub struct Register {
    /// Every declared period.
    pub policies: Vec<Declared>,
}

/// One EHR whose period has run.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DueRow {
    /// The EHR.
    pub ehr_id: Uuid,
    /// The jurisdiction of the period.
    pub jurisdiction: String,
    /// The content kind of the period.
    pub kind: String,
    /// The legal citation of the period.
    pub source: String,
    /// When the period ran out.
    pub due_at: String,
    /// The objects due.
    pub objects_due: u64,
    /// The objects a per-object hold exempts.
    pub objects_held: u64,
}

/// The due list, oldest first.
#[derive(Debug, Deserialize)]
pub struct Due {
    /// The rows.
    pub due: Vec<DueRow>,
}

/// A period to declare in the register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewPeriod {
    /// The content kind: `EHR`, `COMPOSITION`, `EHR_STATUS` or `FOLDER`.
    pub kind: String,
    /// The ISO 3166-1 alpha-2 jurisdiction.
    pub jurisdiction: String,
    /// The EHDS priority category it is keyed on, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// The period, a PostgreSQL interval such as `20 years`.
    pub period: String,
    /// What the period is counted from.
    pub anchor: Anchor,
    /// The legal citation the period rests on.
    pub source: String,
}

impl Cdr {
    /// Declares a period, replacing any earlier one for its kind, category
    /// and jurisdiction (`PUT {extensions}admin/retention/policy`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `400` of a period the register refuses, and the errors of the call.
    pub async fn declare_retention(
        &self,
        credential: &Credential,
        period: &NewPeriod,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, String::from("/admin/retention/policy"));
        request
            .json_body(period, None)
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

    /// Reads the retention register (`GET {extensions}admin/retention/policy`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn retention_register(&self, credential: &Credential) -> Result<Register, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/admin/retention/policy"));
        // NOTE: ITS-REST 1.1.0 overview Requests_and_responses.md: a service adds its error details,
        // here the role the read needs, to the answer of a request with this preference.
        request
            .header("Prefer", "return=representation")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the EHRs whose period has run, at most [`DUE_LIMIT`]
    /// (`GET {extensions}admin/retention/due`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn retention_due(&self, credential: &Credential) -> Result<Due, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/admin/retention/due"));
        request.raw_query(&format!("limit={DUE_LIMIT}"));
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
