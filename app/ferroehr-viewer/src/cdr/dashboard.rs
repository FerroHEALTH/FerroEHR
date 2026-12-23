// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads the dashboard makes: counts by AQL, the template lists and the
//! stored queries (ITS-REST 1.1.0 Query and Definition APIs).
//!
//! Every AQL text is a constant of this module and every value it compares
//! is a query parameter, so no user input reaches a query's text.

use std::collections::BTreeMap;

use http::Method;
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::definition::{QueryList, TemplateList};
use serde::{Deserialize, Serialize};

use crate::cdr::query::Scope;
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

impl Cdr {
    /// Runs the count `aql` over `scope` with `parameters` and reads its one cell.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the result set is not one row of one
    /// whole number, and the errors of the call.
    pub async fn count<K: AsRef<str> + Ord>(
        &self,
        credential: &Credential,
        scope: Scope,
        aql: &str,
        parameters: &BTreeMap<K, String>,
    ) -> Result<u64, CdrError> {
        let set = self.query(credential, scope, aql, parameters).await?;
        match set.rows.as_slice() {
            [row] => match row.as_slice() {
                [cell] => cell.as_u64().ok_or(CdrError::Shape),
                _ => Err(CdrError::Shape),
            },
            _ => Err(CdrError::Shape),
        }
    }

    /// Lists the operational templates of `adl`
    /// (`GET {api}definition/template/{adl}`).
    ///
    /// # Errors
    /// Returns the errors of the call.
    pub async fn templates(
        &self,
        credential: &Credential,
        adl: Adl,
    ) -> Result<TemplateList, CdrError> {
        self.send(
            Request::new(
                Method::GET,
                format!("/definition/template/{}", adl.segment()),
            ),
            credential,
        )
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

/// The ADL release of a template or an archetype, which names its part of
/// the Definition API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Adl {
    /// ADL 1.4.
    #[serde(rename = "1.4")]
    Adl14,
    /// ADL 2.
    #[serde(rename = "2")]
    Adl2,
}

impl Adl {
    /// The release `text` names, `None` for any other text.
    #[must_use]
    pub fn of(text: &str) -> Option<Self> {
        match text {
            "1.4" => Some(Self::Adl14),
            "2" => Some(Self::Adl2),
            _ => None,
        }
    }

    /// The release's segment of a Definition API path, `adl1.4` or `adl2`.
    #[must_use]
    pub const fn segment(self) -> &'static str {
        match self {
            Self::Adl14 => "adl1.4",
            Self::Adl2 => "adl2",
        }
    }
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
