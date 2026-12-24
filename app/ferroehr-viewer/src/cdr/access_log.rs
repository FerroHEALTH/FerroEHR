// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log: the CDR's newest-first page of its records between
//! two instants, and one record.
//!
//! Both are FerroEHR's ITS-REST resources of the draft access log package
//! (`docs/specifications/access-log`, the ITS-REST page):
//! `GET {ext}ehr/{ehr_id}/access_log` with `from`, `to`, `include_self`,
//! `offset` and `fetch`, and `GET {ext}ehr/{ehr_id}/access_log/{uid}`. Each record is
//! the package's own `ACCESS_LOG_RECORD` in its ITS-JSON form, and every read
//! of either resource is itself recorded in the log.

use std::collections::BTreeSet;

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The most records the CDR answers in one page: the resource's own ceiling.
pub const PAGE_ROWS: u16 = 1000;

/// A page of the log: the records, newest first. The resource answers no
/// total count.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LogPage {
    /// The records of the page, newest first.
    pub entries: Vec<AccessLogRecord>,
}

/// The records of a log, each in the text the CDR sent.
#[derive(Default, Serialize, Deserialize)]
pub struct WholeLog {
    /// The records, newest first.
    pub entries: Vec<Box<RawValue>>,
}

/// The uid of a record (`ACCESS_LOG_RECORD.uid`).
#[derive(Deserialize)]
struct Identified {
    uid: Uid,
}

/// A `HIER_OBJECT_ID` as its value.
#[derive(Deserialize)]
struct Uid {
    value: String,
}

impl std::fmt::Debug for WholeLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WholeLog")
            .field("entries", &self.entries.len())
            .finish()
    }
}

/// The instants a page of the log lies between, both included, RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The first, `None` for the oldest record the CDR holds.
    pub from: Option<String>,
    /// The last.
    pub to: String,
}

impl Cdr {
    /// Reads every record of the record's access log, the subject's own reads of
    /// their log among them, page after page of
    /// `GET {extensions}ehr/{ehr_id}/access_log`.
    ///
    /// The log grows while it is read, by each of these reads as well. It is
    /// answered newest first, so a new record moves the older ones down: a page
    /// can repeat records of the page before and never skips one. A repeated
    /// record is left out by its uid, and no clock decides where the log ends.
    ///
    /// # Errors
    /// The errors of [`Cdr::access_log_page`], of the first page that fails, and
    /// [`CdrError::Shape`] for a record without a uid.
    pub async fn access_log_whole(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<WholeLog, CdrError> {
        let mut whole = WholeLog::default();
        let mut held = BTreeSet::new();
        let mut offset = 0;
        loop {
            let mut request = Request::new(Method::GET, format!("/ehr/{ehr_id}/access_log"));
            request.query("include_self", true);
            request.query("offset", offset);
            request.query("fetch", PAGE_ROWS);
            let page: WholeLog = self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?
                .json()
                .map_err(|source| CdrError::Call { source })?;
            let read = page.entries.len();
            for entry in page.entries {
                let Identified { uid } =
                    serde_json::from_str(entry.get()).map_err(|_unnamed| CdrError::Shape)?;
                if held.insert(uid.value) {
                    whole.entries.push(entry);
                }
            }
            if read < usize::from(PAGE_ROWS) {
                return Ok(whole);
            }
            offset += read;
        }
    }

    /// Reads the page of the record's access log at `offset` recorded in
    /// `span`, the subject's own reads of their log among them.
    ///
    /// The request is `GET {ext}ehr/{ehr_id}/access_log` with `from`, `to`,
    /// `include_self=true`, `offset` and `fetch`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of an
    /// EHR the caller may not see and the `409` of a CDR whose audit store is
    /// off among them, and the errors of the call.
    pub async fn access_log_page(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        span: &Span,
        offset: u64,
    ) -> Result<LogPage, CdrError> {
        let mut request = Request::new(Method::GET, format!("/ehr/{ehr_id}/access_log"));
        if let Some(from) = &span.from {
            request.query("from", from);
        }
        request.query("to", &span.to);
        request.query("include_self", true);
        request.query("offset", offset);
        request.query("fetch", PAGE_ROWS);
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the record `uid` of the record's access log
    /// (`GET {ext}ehr/{ehr_id}/access_log/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// record the log does not hold among them, and the errors of the call.
    pub async fn access_log_record(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &str,
    ) -> Result<AccessLogRecord, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/ehr/{ehr_id}/access_log/{}", path_segment(&uid)),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
