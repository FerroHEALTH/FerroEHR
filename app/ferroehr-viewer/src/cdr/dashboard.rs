// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads the dashboard makes: counts by AQL, the template lists and the
//! stored queries (ITS-REST 1.1.0 Query and Definition APIs).
//!
//! Every AQL text is a constant of this module and every value it compares
//! is a query parameter, so no user input reaches a query's text.

use std::collections::BTreeMap;

use http::Method;
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::definition::{QueryList, TemplateList};
use openehr_its::rest::generated::query::ResultSet;

use crate::cdr::{Cdr, CdrError, Credential};

/// Every EHR the CDR holds.
pub const EHRS: &str = "SELECT COUNT(e/ehr_id/value) FROM EHR e";

/// The EHRs created after `$since`.
pub const EHRS_SINCE: &str =
    "SELECT COUNT(e/ehr_id/value) FROM EHR e WHERE e/time_created/value > $since";

/// Every composition the CDR holds.
pub const COMPOSITIONS: &str = "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c";

/// The composition versions committed after `$from` and up to `$to`.
pub const COMMITTED: &str = "SELECT COUNT(v/uid/value) FROM EHR e CONTAINS VERSION v \
     CONTAINS COMPOSITION c \
     WHERE v/commit_audit/time_committed/value > $from \
     AND v/commit_audit/time_committed/value <= $to";

/// The body of an ad hoc query: its AQL and the values of its parameters.
#[derive(serde::Serialize)]
struct Adhoc<'a> {
    q: &'a str,
    query_parameters: &'a BTreeMap<&'a str, String>,
}

impl Cdr {
    /// Runs the count `aql` with `parameters` (`POST {api}query/aql`) and
    /// reads its one cell.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the result set is not one row of one
    /// whole number, and the errors of the call.
    pub async fn count(
        &self,
        credential: &Credential,
        aql: &str,
        parameters: &BTreeMap<&str, String>,
    ) -> Result<u64, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/query/aql"));
        request
            .json_body(
                &Adhoc {
                    q: aql,
                    query_parameters: parameters,
                },
                None,
            )
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let set: ResultSet = self.send(request, credential).await?;
        match set.rows.as_slice() {
            [row] => match row.as_slice() {
                [cell] => cell.as_u64().ok_or(CdrError::Shape),
                _ => Err(CdrError::Shape),
            },
            _ => Err(CdrError::Shape),
        }
    }

    /// Lists the operational templates of `kind`, `adl1.4` or `adl2`
    /// (`GET {api}definition/template/{kind}`).
    ///
    /// # Errors
    /// Returns the errors of the call.
    pub async fn templates(
        &self,
        credential: &Credential,
        kind: TemplateKind,
    ) -> Result<TemplateList, CdrError> {
        let path = match kind {
            TemplateKind::Adl14 => "/definition/template/adl1.4",
            TemplateKind::Adl2 => "/definition/template/adl2",
        };
        self.send(Request::new(Method::GET, path.to_owned()), credential)
            .await
    }

    /// Lists every stored query version (`GET {api}definition/query`).
    ///
    /// # Errors
    /// Returns the errors of the call.
    pub async fn stored_queries(&self, credential: &Credential) -> Result<QueryList, CdrError> {
        self.send(
            Request::new(Method::GET, String::from("/definition/query")),
            credential,
        )
        .await
    }
}

/// The two template formats the Definition API lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateKind {
    /// Operational templates of ADL 1.4.
    Adl14,
    /// Operational templates of ADL 2.
    Adl2,
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{COMMITTED, COMPOSITIONS, EHRS, EHRS_SINCE};

    #[test]
    fn every_dashboard_query_parses() {
        for aql in [EHRS, EHRS_SINCE, COMPOSITIONS, COMMITTED] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }
}
