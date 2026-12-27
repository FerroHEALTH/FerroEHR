// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log review: a page of the access log across the CDR's EHRs.
//!
//! It is AQL over the draft `ACCESS_LOG_ENTRY` class that names no EHR
//! (`POST {api}query/aql`), which the CDR answers to its admin role alone. An
//! entry that was removed is no `ACCESS_LOG_ENTRY` any more, so no page names it.
//! Each record is read as `openehr-rm`'s own type. The CDR writes every read of the
//! log to the log itself.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use jiff::Timestamp;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::draft::access_control::terminology::Term as _;
use openehr_rm::draft::access_control::terminology::log::{Authorisation, Outcome};
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

use crate::cdr::access_log::{Asked, Rows};
use crate::cdr::{Cdr, CdrError, Credential, decode};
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

impl ReviewQuery {
    /// The AQL text of the review, newest first.
    fn aql(&self) -> String {
        let mut aql = String::from(
            "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value >= $from \
             AND l/time_recorded/value <= $to",
        );
        if self.refused {
            aql.push_str(" AND l/outcome/result/defining_code/code_string = '");
            aql.push_str(Outcome::Refused.code());
            aql.push('\'');
        }
        if let Some(ground) = self.ground {
            let kind = match ground {
                Ground::Justification => Authorisation::Justification,
                Ground::Emergency => Authorisation::Emergency,
            };
            // The access policy can admit by the same kind; only a person states a reason.
            aql.push_str(" AND EXISTS l/authorisations[kind/defining_code/code_string = '");
            aql.push_str(kind.code());
            aql.push_str("']/reason");
        }
        aql.push_str(" ORDER BY l/time_recorded/value DESC");
        aql
    }
}

/// A page of the log, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewPage {
    /// The entries.
    pub entries: Vec<AccessLogRecord>,
    /// Whether the query selects entries after these.
    pub more: bool,
}

impl Cdr {
    /// Reads a page of the access log across every EHR.
    ///
    /// AQL counts nothing of the log, so one entry past the page is asked for,
    /// which says whether there is a next one.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `403` of a user who is no administrator and the `409` of a CDR whose local
    /// audit store is off, and the errors of the call.
    pub async fn access_log_review(
        &self,
        credential: &Credential,
        query: &ReviewQuery,
    ) -> Result<ReviewPage, CdrError> {
        let (from, to) = (query.from.to_string(), query.to.to_string());
        let mut request = Request::new(Method::POST, String::from("/query/aql"));
        let body = Asked {
            q: &query.aql(),
            offset: u64::from(query.offset),
            fetch: query.fetch.saturating_add(1),
            query_parameters: BTreeMap::from([("from", from.as_str()), ("to", to.as_str())]),
        };
        request
            .json_body(&body, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        let Rows { rows } = decode(&answer)?;
        let page = usize::from(query.fetch);
        let more = rows.len() > page;
        Ok(ReviewPage {
            entries: rows.into_iter().take(page).map(|(entry,)| entry).collect(),
            more,
        })
    }
}
