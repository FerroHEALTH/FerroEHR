// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The delivery of the CDR's audit records to the Audit Record Repositories
//! its configuration names (IHE ITI-20).
//!
//! The CDR's own extension answers how each sink is doing and which records
//! it parked (`GET {extensions}admin/audit-delivery`), and offers every
//! parked record again (`POST {extensions}admin/audit-delivery/retry`), for
//! its admin role alone. No record's content is in either answer.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};

use crate::cdr::{Cdr, CdrError, Credential};

/// Where a sink delivers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Destination {
    /// The repository's host.
    pub host: String,
    /// Its port.
    pub port: u16,
    /// When the client certificate expires, `None` without one.
    #[serde(rename(
        serialize = "certificateExpires",
        deserialize = "client_certificate_expires_at"
    ))]
    pub certificate_expires: Option<String>,
}

/// Why a sink's last attempt failed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Failed {
    /// The CDR's class of the failure.
    pub class: String,
    /// The HTTP status, of the class `status` alone.
    pub status: Option<u16>,
    /// When it failed.
    pub at: String,
}

/// One sink.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct SinkState {
    /// Its name, `fhir_feed` or `syslog`.
    pub sink: String,
    /// Whether the CDR's configuration names it.
    pub configured: bool,
    /// What it sends, `fhir_r4` or `dicom_syslog`.
    pub format: String,
    /// Where it delivers, `None` when it is no longer configured.
    pub destination: Option<Destination>,
    /// The records it delivered since midnight UTC.
    pub delivered_today: u64,
    /// When it last delivered one.
    pub last_delivered_at: Option<String>,
    /// The records it has still to deliver.
    pub behind: u64,
    /// When the oldest of them was recorded.
    pub oldest_waiting_at: Option<String>,
    /// The records it parked.
    pub parked: u64,
    /// Why it cannot deliver now, `None` while it can.
    pub last_error: Option<Failed>,
}

/// One parked record, which names no content.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct ParkedRecord {
    /// The sink that parked it.
    pub sink: String,
    /// Its log, `system` or `access_log`.
    pub chain: String,
    /// Its id in that log.
    pub record_id: i64,
    /// Why the sink parked it.
    pub reason: String,
    /// When.
    pub parked_at: String,
    /// Whether a retry is asked.
    pub retry: bool,
}

/// The delivery of the audit records.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct Delivery {
    /// Each sink.
    pub sinks: Vec<SinkState>,
    /// How long the CDR keeps its own copy, an ISO 8601 duration; `None`
    /// without end.
    pub local_retention: Option<String>,
    /// The parked records, oldest first, at most 1000.
    pub parked: Vec<ParkedRecord>,
}

/// The body that asks for every parked record.
#[derive(Serialize)]
struct Every {
    all: bool,
}

impl Cdr {
    /// Reads the delivery of the audit records
    /// (`GET {extensions}admin/audit-delivery`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `409` of a CDR whose local audit store is off, and the errors of the
    /// call.
    pub async fn audit_delivery(&self, credential: &Credential) -> Result<Delivery, CdrError> {
        let request = super::detailed(Request::new(
            Method::GET,
            String::from("/admin/audit-delivery"),
        ))?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Offers every parked record again
    /// (`POST {extensions}admin/audit-delivery/retry`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn retry_audit_delivery(&self, credential: &Credential) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/audit-delivery/retry"));
        request
            .json_body(&Every { all: true }, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}
