// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's stored queries: the versions of one
//! (ITS-REST 1.1.0 Definition API), a run of one (Query API) and the
//! deletion of one version (the CDR's own admin route).

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_its::rest::generated::definition::StoredQuery;
use openehr_its::rest::generated::query::{Query, QueryParameters, ResultSet};
use openehr_its::rest::stored_query::{QualifiedQueryName, QueryVersion, VersionPattern};

use crate::cdr::{Cdr, CdrError, Credential};

impl Cdr {
    /// Reads every version of the stored query `name`, highest first
    /// (`GET {api}definition/query/{qualified_query_name}`).
    ///
    /// The CDR reads the name as a prefix pattern, so the versions of other
    /// queries whose names start with `name` are left out here.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn stored_query(
        &self,
        credential: &Credential,
        name: &QualifiedQueryName,
    ) -> Result<Vec<StoredQuery>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/definition/query/{}", path_segment(name)),
        );
        let listed: Vec<StoredQuery> = self.send(request, credential).await?;
        let mut versions: Vec<StoredQuery> = listed
            .into_iter()
            .filter(|query| same_name(&query.name, name))
            .collect();
        versions.sort_by_key(|query| std::cmp::Reverse(query.version));
        Ok(versions)
    }

    /// Runs the stored query `name` at `version` (its latest without one)
    /// with `parameters`, `fetch` rows from `offset`
    /// (`POST {api}query/{qualified_query_name}[/{version}]`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn run_stored(
        &self,
        credential: &Credential,
        name: &QualifiedQueryName,
        version: Option<VersionPattern>,
        parameters: QueryParameters,
        offset: i64,
        fetch: i64,
    ) -> Result<ResultSet, CdrError> {
        let path = match version {
            Some(version) => format!("/query/{}/{}", path_segment(name), path_segment(&version)),
            None => format!("/query/{}", path_segment(name)),
        };
        let mut request = Request::new(Method::POST, path);
        request
            .json_body(
                &Query {
                    offset: Some(offset),
                    fetch: Some(fetch),
                    query_parameters: (!parameters.is_empty()).then_some(parameters),
                    additional_properties: std::collections::BTreeMap::new(),
                },
                None,
            )
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.send(request, credential).await
    }

    /// Deletes the one version `version` of the stored query `name`
    /// (`DELETE {api}admin/query/{qualified_query_name}/{version}`, the
    /// CDR's own admin route, which answers `204`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, the `404` of a
    /// version the CDR does not hold among them, and the errors of the call.
    pub async fn delete_stored(
        &self,
        credential: &Credential,
        name: &QualifiedQueryName,
        version: QueryVersion,
    ) -> Result<(), CdrError> {
        let request = Request::new(
            Method::DELETE,
            format!(
                "/admin/query/{}/{}",
                path_segment(name),
                path_segment(&version)
            ),
        );
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }
}

/// Whether `stored` names the query `name`.
// NOTE: ITS-REST 1.1.0 overview, Composite Identifiers and Case: a stored query's name is
// matched case-insensitively.
fn same_name(stored: &QualifiedQueryName, name: &QualifiedQueryName) -> bool {
    stored.to_string().eq_ignore_ascii_case(&name.to_string())
}

/// The names of the `$` parameters `aql` uses, each once, in the order they
/// first appear, without their `$`; an AQL text that does not lex names none.
#[must_use]
pub fn parameters_of(aql: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    // NOTE: a text the lexer refuses is legitimately one whose parameters the page cannot name,
    // and the CDR still answers its own error when it runs.
    for token in openehr_query::lexer::lex(aql).unwrap_or_default() {
        if let openehr_query::lexer::Token::Parameter(name) = token {
            let bare = name.trim_start_matches('$').to_owned();
            if !names.contains(&bare) {
                names.push(bare);
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::parameters_of;

    #[test]
    fn the_parameters_are_named_once_in_order_and_a_string_holds_none() {
        let aql = "SELECT c FROM EHR e[ehr_id/value = $ehr_id] CONTAINS COMPOSITION c \
                   WHERE c/name/value = '$not' AND c/context/start_time/value >= $since \
                   AND e/ehr_id/value = $ehr_id";
        assert_eq!(parameters_of(aql), vec!["ehr_id", "since"]);
    }

    #[test]
    fn a_text_that_does_not_lex_names_no_parameter() {
        assert_eq!(parameters_of("SELECT 'unclosed"), Vec::<String>::new());
    }
}
