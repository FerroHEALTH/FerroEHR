// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's stored queries: the versions of one
//! (ITS-REST 1.1.0 Definition API), a run of one (Query API) and the
//! deletion of one version (the CDR's own admin route).

use http::{Method, StatusCode};
use openehr_its::rest::client::{Answer, ClientError, Request, path_segment};
use openehr_its::rest::generated::definition::StoredQuery;
use openehr_its::rest::generated::query::{Query, QueryParameters, ResultSet};
use openehr_its::rest::stored_query::{QualifiedQueryName, QueryVersion, VersionPattern};

use crate::cdr::{Cdr, CdrError, Credential};

/// The request that runs the stored query `name` at `version` with
/// `parameters` and the rows of `window` (`offset`, `fetch`), when one is
/// given.
fn stored(
    name: &QualifiedQueryName,
    version: Option<VersionPattern>,
    parameters: QueryParameters,
    window: Option<(i64, i64)>,
) -> Result<Request, CdrError> {
    let path = match version {
        Some(version) => format!("/query/{}/{}", path_segment(name), path_segment(&version)),
        None => format!("/query/{}", path_segment(name)),
    };
    let mut request = Request::new(Method::POST, path);
    request
        .json_body(
            &Query {
                offset: window.map(|(offset, _)| offset),
                fetch: window.map(|(_, fetch)| fetch),
                query_parameters: (!parameters.is_empty()).then_some(parameters),
                additional_properties: std::collections::BTreeMap::new(),
            },
            None,
        )
        .map_err(|source: ClientError| CdrError::Call { source })?;
    Ok(request)
}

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
    /// with `parameters`, the rows of `window` (`offset`, `fetch`) when one is given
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
        window: Option<(i64, i64)>,
    ) -> Result<ResultSet, CdrError> {
        let request = stored(name, version, parameters, window)?;
        self.send(request, credential).await
    }

    /// Runs the stored query `name` at `version` (its latest without one)
    /// with `parameters` for every row, and returns the CDR's answer as it
    /// sent it, as [`Cdr::export_aql`] does.
    ///
    /// # Errors
    /// The errors of [`Cdr::run_stored`] but the decoding.
    pub async fn export_stored(
        &self,
        credential: &Credential,
        name: &QualifiedQueryName,
        version: Option<VersionPattern>,
        parameters: QueryParameters,
    ) -> Result<Answer, CdrError> {
        let request = stored(name, version, parameters, None)?;
        self.answer(&self.api, request, credential, StatusCode::OK)
            .await
    }

    /// Stores `aql` as the version `version` of the stored query `name`
    /// (`PUT {api}definition/query/{qualified_query_name}/{version}?query_type=AQL`,
    /// a `text/plain` body, ITS-REST 1.1.0 Definition API).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `409` of a
    /// version the CDR already holds and the `400` of AQL it refuses among
    /// them, and the errors of the call.
    pub async fn store_query(
        &self,
        credential: &Credential,
        name: &QualifiedQueryName,
        version: QueryVersion,
        aql: &str,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!(
                "/definition/query/{}/{}",
                path_segment(name),
                path_segment(&version)
            ),
        );
        request.query("query_type", "AQL");
        request.raw_body(
            aql.to_owned(),
            Some(http::HeaderValue::from_static("text/plain; charset=utf-8")),
        );
        self.answer(&self.api, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }

    /// Deletes the one version `version` of the stored query `name`
    /// (`DELETE {ext}admin/query/{qualified_query_name}/{version}`, the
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
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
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
