// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log review: a page of the access log across the CDR's EHRs, the
//! verification of its chain, its signed checkpoints and the erasure of an
//! entry a law orders.
//!
//! All are the CDR's own extension (`{extensions}admin/access-log` and
//! `/verify`, `/checkpoint` and `/erase` below it), for its admin role alone.
//! Each record is the draft `ACCESS_LOG_RECORD` FerroEHR proposes, read as
//! `openehr-rm`'s own type. The CDR writes every read of the log to the log itself.

use http::{Method, StatusCode};
use jiff::Timestamp;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::draft::access_control::terminology::Term as _;
use openehr_rm::draft::access_control::terminology::log::{Authorisation, Outcome};
use openehr_rm::draft::access_log::access_log::access_log_checkpoint::AccessLogCheckpoint;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use serde::{Deserialize, Serialize};

use crate::cdr::care_write::coded;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::views::access_log::Ground;

/// What a page of the review asks the CDR for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewQuery {
    /// The first instant, included.
    pub from: Timestamp,
    /// The last instant, included.
    pub to: Timestamp,
    /// Only the refused accesses.
    pub refused: bool,
    /// Only the accesses this ground admitted.
    pub ground: Option<Ground>,
    /// The records skipped.
    pub offset: u32,
    /// The most records answered.
    pub fetch: u16,
}

/// How many records of a review an emergency admitted, and how many were
/// refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ReviewCounts {
    /// The records an emergency admitted.
    pub emergency: u64,
    /// The refused records.
    pub refused: u64,
}

/// A page of the log, newest first.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReviewPage {
    /// The records, entries and tombstones.
    pub entries: Vec<AccessLogRecord>,
    /// The records the query selects.
    pub total: u64,
    /// The counts among them.
    pub counts: ReviewCounts,
}

/// What the verification of the log found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Verification {
    /// Whether a checkpoint was there to verify against and nothing failed.
    pub intact: bool,
    /// The checkpoint the log was verified against.
    pub checkpoint: Option<Checkpoint>,
}

/// The checkpoint a verification read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Checkpoint {
    /// When the checkpoint was sealed.
    pub time_sealed: String,
}

/// The provision of a law that orders an erasure, as the administrator names
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provision {
    /// The law: its European Legislation Identifier, or another code system.
    pub law: String,
    /// The provision's code within the law.
    pub code: String,
    /// The provision in words, which the tombstone shows.
    pub words: String,
}

/// The body of an erasure: the entry and the grounds its tombstone names.
#[derive(Serialize)]
struct Erasure<'a> {
    uid: &'a str,
    grounds: [DvText; 1],
}

impl Cdr {
    /// Reads a page of the access log across every EHR
    /// (`GET {extensions}admin/access-log`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `409` of a CDR whose local audit store is off, and the errors of the
    /// call.
    pub async fn access_log_review(
        &self,
        credential: &Credential,
        query: &ReviewQuery,
    ) -> Result<ReviewPage, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/admin/access-log"));
        request.query("from", query.from);
        request.query("to", query.to);
        if query.refused {
            request.query(
                "outcome",
                format!("openehr_access|{}", Outcome::Refused.code()),
            );
        }
        if let Some(ground) = query.ground {
            let kind = match ground {
                Ground::Justification => Authorisation::Justification,
                Ground::Emergency => Authorisation::Emergency,
            };
            request.query("justification", kind.code());
        }
        request.query("offset", query.offset);
        request.query("fetch", query.fetch);
        let request = super::detailed(request)?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Verifies the access log's chain and seals
    /// (`POST {extensions}admin/access-log/verify`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn verify_access_log(
        &self,
        credential: &Credential,
    ) -> Result<Verification, CdrError> {
        let request = Request::new(Method::POST, String::from("/admin/access-log/verify"));
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the newest signed checkpoint of the access log, `None` when the
    /// log has none (`GET {extensions}admin/access-log/checkpoint`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn access_log_checkpoint(
        &self,
        credential: &Credential,
    ) -> Result<Option<AccessLogCheckpoint>, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/access-log/checkpoint"));
        match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => super::decode(&answer).map(Some),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Signs a checkpoint of the head of the access log
    /// (`POST {extensions}admin/access-log/checkpoint`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an empty log and the `409` of a CDR that holds no signing
    /// key, and the errors of the call.
    pub async fn sign_access_log_checkpoint(
        &self,
        credential: &Credential,
    ) -> Result<(), CdrError> {
        let request = Request::new(Method::POST, String::from("/admin/access-log/checkpoint"));
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }

    /// Replaces the entry `uid` of the access log by its tombstone, on the
    /// ground of `provision` (`POST {extensions}admin/access-log/erase`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an unknown entry and the `409` of one removed before, and the
    /// errors of the call.
    pub async fn erase_access_log_entry(
        &self,
        credential: &Credential,
        uid: &str,
        provision: &Provision,
    ) -> Result<(), CdrError> {
        let erasure = Erasure {
            uid,
            grounds: [coded(&provision.words, &provision.code, &provision.law)],
        };
        let mut request = Request::new(Method::POST, String::from("/admin/access-log/erase"));
        request
            .json_body(&erasure, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}
