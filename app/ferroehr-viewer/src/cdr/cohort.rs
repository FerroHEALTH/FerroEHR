// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The count of a cohort.
//!
//! It is an ad hoc AQL count (`POST {api}query/aql`), or, with an age among
//! the criteria, the CDR's cohort query over the EHRs its `age_band`
//! predicate selects (`POST {ext}query/cohort`, the CDR's own extension),
//! which withholds a count under its small-cell threshold.

use http::Method;
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::query::QueryParameters;
use serde::{Deserialize, Serialize};

use crate::cdr::{Cdr, CdrError, Credential};
use crate::views::cohort::{Bound, Counted, Counting};

/// The `age_band` predicate of a cohort query.
#[derive(Serialize)]
struct Predicate<'a> {
    /// The predicate key.
    name: &'a str,
    /// The band, `{low}-{high}`.
    value: &'a str,
}

/// The body of a cohort query.
#[derive(Serialize)]
struct CohortQuery<'a> {
    /// The count AQL.
    q: &'a str,
    /// The predicates, intersected.
    cohort: [Predicate<'a>; 1],
    /// The AQL's parameters.
    #[serde(skip_serializing_if = "QueryParameters::is_empty")]
    query_parameters: QueryParameters,
}

/// The facts the CDR stamps on a cohort's result set.
#[derive(Deserialize)]
struct Facts {
    /// How many EHRs the predicates select; for none, the CDR runs no AQL and
    /// answers no row.
    size: u64,
    /// Whether the small-cell threshold withheld the rows.
    suppressed: bool,
}

/// The meta block of a cohort's result set, read for its facts.
#[derive(Deserialize)]
struct Meta {
    /// The cohort facts.
    cohort: Facts,
}

/// A cohort count's result set: one row of one count, or none when withheld.
#[derive(Deserialize)]
struct Answer {
    /// The meta block.
    meta: Meta,
    /// The rows.
    rows: Vec<(u64,)>,
}

/// The `query_parameters` of `counting`: a number as a JSON number.
///
/// # Panics
/// Panics on a number that does not read, which the handler refuses first.
#[expect(
    clippy::expect_used,
    reason = "the cohort handler admits only a finite number as a number's text"
)]
fn parameters(counting: &Counting) -> QueryParameters {
    counting
        .parameters
        .iter()
        .map(|(name, bound)| {
            let value = match bound {
                Bound::Text(text) => serde_json::Value::String(text.clone()),
                Bound::Number(text) => serde_json::Value::Number(
                    text.parse::<serde_json::Number>()
                        .expect("a criterion's number should have been checked as one"),
                ),
            };
            (name.clone(), value)
        })
        .collect()
}

impl Cdr {
    /// Counts the EHRs `counting` selects.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` (the cohort
    /// query answers `404` while the deployment binds no predicate),
    /// [`CdrError::Shape`] for an answer that is not one count or a value
    /// that is not a number, and the errors of the call.
    pub async fn cohort_count(
        &self,
        credential: &Credential,
        counting: &Counting,
    ) -> Result<Counted, CdrError> {
        let bound = parameters(counting);
        let Some(band) = counting.age_band.as_deref() else {
            let set = self.run_aql(credential, &counting.aql, bound, None).await?;
            return match set.rows.as_slice() {
                [row] => match row.as_slice() {
                    [cell] => cell.as_u64().map(Counted::of).ok_or(CdrError::Shape),
                    _ => Err(CdrError::Shape),
                },
                _ => Err(CdrError::Shape),
            };
        };
        let mut request = Request::new(Method::POST, String::from("/query/cohort"));
        request
            .json_body(
                &CohortQuery {
                    q: &counting.aql,
                    cohort: [Predicate {
                        name: "age_band",
                        value: band,
                    }],
                    query_parameters: bound,
                },
                None,
            )
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer: Answer = self
            .answer(&self.extensions, request, credential, http::StatusCode::OK)
            .await?
            .json()
            .map_err(|source| CdrError::Call { source })?;
        let cohort = answer.meta.cohort;
        match answer.rows.as_slice() {
            _ if cohort.suppressed => Ok(Counted::Withheld),
            [] if cohort.size == 0 => Ok(Counted::of(0)),
            [(n,)] => Ok(Counted::of(*n)),
            _ => Err(CdrError::Shape),
        }
    }
}
