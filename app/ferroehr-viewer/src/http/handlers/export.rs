// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A query's whole result as a file: `POST /queries/export` for the AQL of
//! the editor and the builder, `POST /queries/stored/{name}/export` for a
//! stored query.
//!
//! The query runs without a window, which a CDR answers with every row or
//! refuses, so a file never leaves rows out without a word. The AQL and the
//! values travel in the request's body and never in an address, a file name
//! or a log.

use std::collections::BTreeMap;

use axum::extract::Path;
use http::StatusCode;
use http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_its::rest::client::Answer;
use openehr_its::rest::generated::query::ResultSet;

use crate::cdr::query::parameters;
use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::stored::{Mode, named, pattern};
use crate::views::aql::check;
use crate::views::csv::csv;
use crate::views::user::Signed;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/queries/export", ad_hoc);
    route.post("/queries/stored/{name}/export", stored);
}

/// The kinds of file a result is written as.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, Enum)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    /// Comma-separated values (RFC 4180).
    Csv,
    /// The CDR's own result set, as it answered it.
    Json,
}

/// A run to export, as the editor and the builder post it.
#[laravel::input]
#[validate(anyone)]
pub struct AdHocInput {
    /// The kind of file.
    format: Format,
    /// The AQL that ran.
    #[validate(required.message("required"), max_length(100_000).message("long"))]
    aql: String,
    /// The value of each `$` parameter by its name without the `$`.
    #[serde(default)]
    parameters: BTreeMap<String, Option<String>>,
}

impl std::fmt::Debug for AdHocInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdHocInput")
            .field("format", &self.format)
            .field("parameters", &self.parameters.len())
            .finish_non_exhaustive()
    }
}

/// A stored query's run to export, as the Run tab posts it.
#[laravel::input]
#[validate(anyone)]
pub struct StoredInput {
    /// The kind of file.
    format: Format,
    /// Which version ran.
    mode: Mode,
    /// The version or prefix, for a run that names one.
    version: Option<String>,
    /// The value of each `$` parameter by its name without the `$`.
    #[serde(default)]
    parameters: BTreeMap<String, Option<String>>,
}

impl std::fmt::Debug for StoredInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredInput")
            .field("format", &self.format)
            .field("mode", &self.mode)
            .field("parameters", &self.parameters.len())
            .finish_non_exhaustive()
    }
}

/// `POST /queries/export`: every row of the posted AQL as a file.
///
/// # Errors
/// Fails validation with `aql` for a text that is no AQL; a refusal or a
/// failure of the CDR is answered under its own status.
pub async fn ad_hoc(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<AdHocInput>,
) -> laravel::Result<Response> {
    if !check(&input.aql).diagnostics.is_empty() {
        invalid!(aql => "invalid");
    }
    let answer = cdr
        .export_aql(&credential, &input.aql, parameters(&input.parameters))
        .await;
    Ok(file(answer, input.format))
}

/// `POST /queries/stored/{name}/export`: every row of the stored query at
/// the posted version as a file.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar and validation with
/// `version` for a version or prefix outside the grammar its mode takes; a
/// refusal or a failure of the CDR is answered under its own status.
pub async fn stored(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
    Valid(input): Valid<StoredInput>,
) -> laravel::Result<Response> {
    let name = named(&name)?;
    let version = pattern(input.mode, input.version.as_deref())?;
    let answer = cdr
        .export_stored(&credential, &name, version, parameters(&input.parameters))
        .await;
    Ok(file(answer, input.format))
}

/// The CDR's `answer` as a file to keep, named by its day alone, or its
/// failure under the CDR's own status for the page to draw.
fn file(answer: Result<Answer, CdrError>, format: Format) -> Response {
    let written = answer.and_then(|answer| match format {
        Format::Json => Ok(answer.body().to_vec()),
        Format::Csv => answer
            .json::<ResultSet>()
            .map(|set| csv(&set).into_bytes())
            .map_err(|source| CdrError::Call { source }),
    });
    let written = match written {
        Ok(written) => written,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "query export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            return (failure.answered(), Json(failure)).into_response();
        }
    };
    let (kind, extension) = match format {
        Format::Csv => ("text/csv; charset=utf-8; header=present", "csv"),
        Format::Json => ("application/json", "json"),
    };
    let day = jiff::Timestamp::now().strftime("%Y-%m-%d");
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, kind.to_owned()),
            (
                CONTENT_DISPOSITION,
                format!("attachment; filename=\"query-result-{day}.{extension}\""),
            ),
        ],
        written,
    )
        .into_response()
}
