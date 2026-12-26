// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ad hoc AQL query (ITS-REST 1.1.0 Query API, `POST {api}query/aql`).
//!
//! Every AQL text the viewer's own pages run is a constant of the module
//! that reads it, and every value it compares is a query parameter. The AQL
//! page sends the text its user writes, which the CDR checks and runs under
//! that user's own credential like any other client's query.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{Answer, ClientError, Request};
use openehr_its::rest::generated::query::{AdhocQueryExecute, QueryParameters, ResultSet};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// The body of an ad hoc query: its AQL and the values of its parameters.
#[derive(serde::Serialize)]
struct Adhoc<'a> {
    q: &'a str,
    query_parameters: &'a BTreeMap<&'a str, String>,
}

/// The header that runs a query within a single EHR (ITS-REST 1.1.0
/// `docs/query/Request.md`, "About the `ehr_id` parameter").
pub(super) const EHR: &str = "openehr-ehr-id";

/// Whose data a query of the viewer's own reads.
///
/// Every caller says which, since the CDR reads a query that names no EHR
/// as one over the population, and leaves out of it each EHR whose
/// `EHR_STATUS.is_queryable` is false, whatever its `WHERE` clause says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every EHR the user may read and the population holds.
    Population,
    /// This EHR alone: the request names it, and the query compares it as
    /// `$ehr_id`.
    Record(Uuid),
}

impl Cdr {
    /// Runs `aql` over `scope` with `parameters` and answers its result set;
    /// a query over one record gets `$ehr_id` from its scope.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    // NOTE: ITS-REST 1.1.0 docs/query/Request.md: `ehr_id` "SHOULD be supplied by clients when
    // executing single EHR queries" and "MUST NOT be supplied for 'population queries'".
    pub async fn query<K: AsRef<str> + Ord>(
        &self,
        credential: &Credential,
        scope: Scope,
        aql: &str,
        parameters: &BTreeMap<K, String>,
    ) -> Result<ResultSet, CdrError> {
        let mut compared: BTreeMap<&str, String> = parameters
            .iter()
            .map(|(name, value)| (name.as_ref(), value.clone()))
            .collect();
        let mut request = Request::new(Method::POST, String::from("/query/aql"));
        if let Scope::Record(ehr_id) = scope {
            let ehr_id = ehr_id.to_string();
            request
                .header(EHR, &ehr_id)
                .map_err(|source: ClientError| CdrError::Call { source })?;
            compared.insert("ehr_id", ehr_id);
        }
        request
            .json_body(
                &Adhoc {
                    q: aql,
                    query_parameters: &compared,
                },
                None,
            )
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.send(request, credential).await
    }
}

impl Cdr {
    /// Runs the ad hoc `aql` with `parameters`, the rows of `window`
    /// (`offset`, `fetch`) when one is given (`POST {api}query/aql`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `400` of a
    /// query the CDR refuses among them, and the errors of the call.
    // NOTE: ITS-REST 1.1.0 docs/query/Request.md: `fetch` "cannot be combined with AQL-top", so a
    // query that carries its own window is sent without one.
    pub async fn run_aql(
        &self,
        credential: &Credential,
        aql: &str,
        parameters: QueryParameters,
        window: Option<(i64, i64)>,
    ) -> Result<ResultSet, CdrError> {
        self.send(ad_hoc(aql, parameters, window)?, credential)
            .await
    }

    /// Runs the ad hoc `aql` with `parameters` for every row, and returns the
    /// CDR's answer as it sent it. Without a window a CDR answers every row,
    /// or refuses a query of more rows than it serves at once.
    ///
    /// # Errors
    /// The errors of [`Cdr::run_aql`] but the decoding.
    pub async fn export_aql(
        &self,
        credential: &Credential,
        aql: &str,
        parameters: QueryParameters,
    ) -> Result<Answer, CdrError> {
        let request = ad_hoc(aql, parameters, None)?;
        self.answer(&self.api, request, credential, StatusCode::OK)
            .await
    }
}

/// The request that runs the ad hoc `aql` with `parameters` and the rows of
/// `window` (`offset`, `fetch`), when one is given.
fn ad_hoc(
    aql: &str,
    parameters: QueryParameters,
    window: Option<(i64, i64)>,
) -> Result<Request, CdrError> {
    let mut request = Request::new(Method::POST, String::from("/query/aql"));
    request
        .json_body(
            &AdhocQueryExecute {
                q: aql.to_owned(),
                offset: window.map(|(offset, _)| offset),
                fetch: window.map(|(_, fetch)| fetch),
                query_parameters: (!parameters.is_empty()).then_some(parameters),
                additional_properties: BTreeMap::new(),
            },
            None,
        )
        .map_err(|source: ClientError| CdrError::Call { source })?;
    Ok(request)
}

/// The value the text of a parameter's field binds: a JSON number when the
/// text is one, the text inside the quotes of a quoted text, else the text.
// NOTE: ITS-REST 1.1.0 docs/query/Request.md, Query parameters: `query_parameters` maps each name
// to a JSON value, so a number such as a LIMIT is sent as a number and a quoted one as text.
#[expect(
    clippy::disallowed_types,
    reason = "an AQL parameter's value is ITS-REST-open JSON (QueryParameters)"
)]
fn bound(text: &str) -> serde_json::Value {
    if let Some(quoted) = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        return serde_json::Value::String(quoted.to_owned());
    }
    match serde_json::from_str::<serde_json::Number>(text) {
        Ok(number) => serde_json::Value::Number(number),
        Err(_) => serde_json::Value::String(text.to_owned()),
    }
}

/// The `query_parameters` of the fields of a form: each field's text bound
/// as a number when it reads as one and as text otherwise; an empty field
/// binds nothing.
#[must_use]
pub fn parameters(fields: &BTreeMap<String, Option<String>>) -> QueryParameters {
    fields
        .iter()
        .filter_map(|(name, value)| {
            let value = value.as_deref()?.trim();
            (!value.is_empty()).then(|| (name.clone(), bound(value)))
        })
        .collect()
}

/// `text` with the wildcards and the escape of an AQL `LIKE` pattern escaped
/// (AQL 1.1, the `LIKE` operator: `*` and `?` match, `\` escapes).
#[must_use]
pub fn like_literal(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '*' | '?' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// The spellings of `term` a search compares, since AQL compares the case of
/// letters: as typed, each word capitalised, all capitals and all small.
#[must_use]
pub fn spellings(term: &str) -> BTreeSet<String> {
    let capitalised: Vec<String> = term
        .split_whitespace()
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(letters.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect();
    BTreeSet::from([
        term.to_owned(),
        capitalised.join(" "),
        term.to_uppercase(),
        term.to_lowercase(),
    ])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{like_literal, parameters, spellings};

    #[test]
    fn a_term_is_compared_in_each_of_its_spellings() {
        let spelled: Vec<String> = spellings("ada pROEF").into_iter().collect();
        assert_eq!(
            spelled,
            ["ADA PROEF", "Ada Proef", "ada pROEF", "ada proef"]
        );
        assert_eq!(spellings("SYN-1").len(), 3);
    }

    #[test]
    fn a_number_binds_as_a_number_and_a_quoted_one_as_text() {
        let fields = BTreeMap::from([
            (String::from("limit"), Some(String::from(" 10 "))),
            (String::from("code"), Some(String::from("\"10\""))),
            (String::from("since"), Some(String::from("2026-11-01"))),
            (String::from("empty"), Some(String::from("  "))),
            (String::from("absent"), None),
        ]);
        let bound = serde_json::to_string(&parameters(&fields)).expect("a JSON object");
        assert_eq!(bound, r#"{"code":"10","limit":10,"since":"2026-11-01"}"#);
    }

    #[test]
    fn a_name_keeps_its_wildcards_literal() {
        assert_eq!(like_literal(r"a*b?c\"), r"a\*b\?c\\");
    }
}
