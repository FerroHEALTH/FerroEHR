// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log: the CDR's newest-first page of its records between
//! two instants, and one record, read with AQL over `ACCESS_LOG_ENTRY`.
//!
//! The class is the draft access log package's (`docs/specifications/access-log`),
//! and each row is its `ACCESS_LOG_RECORD` in ITS-JSON. The CDR shows the
//! subject of care and their representative the subject view, an
//! administrator the full view and anyone else nothing, and it records every
//! one of these queries in the log.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::cdr::query::EHR;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The most records the viewer asks the CDR for in one page.
pub const PAGE_ROWS: u16 = 1000;

/// Every record of the log, newest first.
const WHOLE: &str = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id \
     ORDER BY l/time_recorded/value DESC";

/// The records up to an instant, newest first.
const UNTIL: &str = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id \
     AND l/time_recorded/value <= $to ORDER BY l/time_recorded/value DESC";

/// The records between two instants, newest first.
const BETWEEN: &str = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id \
     AND l/time_recorded/value >= $from AND l/time_recorded/value <= $to \
     ORDER BY l/time_recorded/value DESC";

/// One record.
const ONE: &str = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id \
     AND l/uid/value = $uid";

/// The body of a query over the log.
#[derive(Serialize)]
pub(super) struct Asked<'a> {
    /// The AQL text.
    pub(super) q: &'a str,
    /// The rows skipped.
    pub(super) offset: u64,
    /// The most rows answered.
    pub(super) fetch: u16,
    /// The values of the parameters the text names.
    pub(super) query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The result set of a query that selects the record alone.
#[derive(Deserialize)]
pub(super) struct Rows<T> {
    /// The rows.
    pub(super) rows: Vec<(T,)>,
}

/// The records of a log, each in the text the CDR sent.
#[derive(Default, Serialize)]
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
    /// their log among them, page after page.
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
            let page: Vec<Box<RawValue>> = self
                .log_rows(credential, ehr_id, (WHOLE, &[]), offset)
                .await?;
            let last = page.len() < usize::from(PAGE_ROWS);
            for entry in page {
                let Identified { uid } =
                    serde_json::from_str(entry.get()).map_err(|_unnamed| CdrError::Shape)?;
                if held.insert(uid.value) {
                    whole.entries.push(entry);
                }
            }
            if last {
                return Ok(whole);
            }
            offset += u64::from(PAGE_ROWS);
        }
    }

    /// Reads the page of the record's access log at `offset` recorded in
    /// `span`, newest first, the subject's own reads of their log among them.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `403` or
    /// `404` of an EHR the caller may not see and the `409` of a CDR whose
    /// audit store is off among them, and the errors of the call.
    pub async fn access_log_page(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        span: &Span,
        offset: u64,
    ) -> Result<Vec<AccessLogRecord>, CdrError> {
        let to = ("to", span.to.as_str());
        match &span.from {
            Some(from) => {
                let between = [("from", from.as_str()), to];
                self.log_rows(credential, ehr_id, (BETWEEN, &between), offset)
                    .await
            }
            None => {
                self.log_rows(credential, ehr_id, (UNTIL, &[to]), offset)
                    .await
            }
        }
    }

    /// Reads the record `uid` of the record's access log, `None` when the log
    /// holds none the user may read.
    ///
    /// # Errors
    /// The errors of [`Cdr::access_log_page`].
    pub async fn access_log_record(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &str,
    ) -> Result<Option<AccessLogRecord>, CdrError> {
        let rows = self
            .log_rows(credential, ehr_id, (ONE, &[("uid", uid)]), 0)
            .await?;
        Ok(rows.into_iter().next())
    }

    /// The records the query and its values `asked` select in the log of
    /// `ehr_id`, from `offset`.
    ///
    /// The request names the EHR as its scope, which a patient's token needs.
    /// A record its subject restricted answers `404` to that scope, and its
    /// log stays open to an administrator, so the `404` is asked again with
    /// the EHR in the query alone; it stands when that finds nothing.
    async fn log_rows<T: DeserializeOwned>(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        asked: (&str, &[(&str, &str)]),
        offset: u64,
    ) -> Result<Vec<T>, CdrError> {
        let absent = match self
            .log_query(credential, ehr_id, true, asked, offset)
            .await
        {
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => error,
            answered => return answered,
        };
        match self
            .log_query(credential, ehr_id, false, asked, offset)
            .await
        {
            Ok(rows) if rows.is_empty() && offset == 0 => Err(absent),
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => Err(absent),
            answered => answered,
        }
    }

    /// Runs the query of `log_rows`, the EHR its scope when `scoped`.
    async fn log_query<T: DeserializeOwned>(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        scoped: bool,
        (q, values): (&str, &[(&str, &str)]),
        offset: u64,
    ) -> Result<Vec<T>, CdrError> {
        let ehr_id = ehr_id.to_string();
        let mut request = Request::new(Method::POST, String::from("/query/aql"));
        if scoped {
            request
                .header(EHR, &ehr_id)
                .map_err(|source: ClientError| CdrError::Call { source })?;
        }
        let mut query_parameters: BTreeMap<&str, &str> = values.iter().copied().collect();
        query_parameters.insert("ehr_id", &ehr_id);
        let body = Asked {
            q,
            offset,
            fetch: PAGE_ROWS,
            query_parameters,
        };
        request
            .json_body(&body, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        let Rows { rows } = decode(&answer)?;
        Ok(rows.into_iter().map(|(record,)| record).collect())
    }
}
