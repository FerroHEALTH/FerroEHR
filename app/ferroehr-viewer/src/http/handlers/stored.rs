// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored queries, their definitions, runs and versions.
//!
//! `GET /queries/stored` lists them, and `/queries/stored/{name}` is one
//! query's definition, `.../run` its run and `.../versions` its versions,
//! one of which `DELETE .../versions/{version}` deletes.
//!
//! A path holds a stored query's qualified name and version, never a value
//! a run binds: the parameters travel in the run's `POST` body, so no
//! subject id reaches an address or a log line.

use std::collections::BTreeMap;

use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_its::rest::client::path_segment;
use openehr_its::rest::stored_query::{QualifiedQueryName, QueryVersion, VersionPattern};

use crate::cdr::Cdr;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::stored::{Detail, Ran, listed};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/queries/stored", index);
    route.get("/queries/stored/{name}", definition);
    route.get("/queries/stored/{name}/run", run_form);
    route.post("/queries/stored/{name}/run", run);
    route.get("/queries/stored/{name}/versions", versions);
    route.delete("/queries/stored/{name}/versions/{version}", delete);
}

/// The rows a page of a run holds.
const PAGE_ROWS: u16 = 25;

/// Which version a run asks for, as the form posts it.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, Enum)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// The latest version: no version is sent.
    Latest,
    /// The latest version a `{major}` or `{major}.{minor}` prefix matches.
    Prefix,
    /// The one exact version, `major.minor.patch`.
    Exact,
}

/// A run of a stored query as the Run tab posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct RunInput {
    /// Which version runs.
    mode: Mode,
    /// The version or prefix, for a run that names one.
    version: Option<String>,
    /// The value of each `$` parameter by its name without the `$`.
    #[serde(default)]
    parameters: BTreeMap<String, Option<String>>,
    /// The page of the result, from zero.
    #[serde(default)]
    page: u32,
}

impl std::fmt::Debug for RunInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunInput")
            .field("mode", &self.mode)
            .field("parameters", &self.parameters.len())
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

/// The stored query `name` names, or the not-found page for a name outside
/// the grammar.
fn named(name: &str) -> laravel::Result<QualifiedQueryName> {
    match name.parse() {
        Ok(name) => Ok(name),
        Err(_) => laravel::abort!(404),
    }
}

/// The stored query `name` with its versions, or the not-found page when
/// the CDR holds none.
async fn query(
    cdr: &Cdr,
    credential: &crate::cdr::Credential,
    name: &QualifiedQueryName,
) -> laravel::Result<Part<Detail>> {
    match cdr.stored_query(credential, name).await {
        Ok(versions) => match Detail::of(versions) {
            Some(detail) => Ok(Part::Read { value: detail }),
            None => laravel::abort!(404),
        },
        Err(error) => Ok(Part::of(
            "stored query",
            Err::<Detail, _>(error),
            std::convert::identity,
        )),
    }
}

/// `GET /queries/stored`: every stored query by name with its latest
/// version.
pub async fn index(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let queries = Part::of(
        "stored queries",
        cdr.stored_queries(&credential).await,
        listed,
    );
    inertia::render("Queries/Stored", props! { queries => queries })
}

/// `GET /queries/stored/{name}`: the query's latest AQL, its parameters and
/// what the CDR knows of it.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar or a query the CDR
/// does not hold.
pub async fn definition(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
) -> laravel::Result<Page> {
    let name = named(&name)?;
    let query = query(&cdr, &credential, &name).await?;
    Ok(inertia::render(
        "Queries/StoredQuery/Definition",
        props! { query => query },
    ))
}

/// `GET /queries/stored/{name}/versions`: every version of the query,
/// highest first.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar or a query the CDR
/// does not hold.
pub async fn versions(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
) -> laravel::Result<Page> {
    let name = named(&name)?;
    let query = query(&cdr, &credential, &name).await?;
    Ok(inertia::render(
        "Queries/StoredQuery/Versions",
        props! { query => query },
    ))
}

/// The version a link to the run form picks, `?version=major.minor.patch`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Picked {
    /// The exact version the form starts with; none starts with the latest.
    pub version: Option<String>,
}

/// `GET /queries/stored/{name}/run`: the run form, before a run, at the
/// latest version or the one the link picks.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar or a query the CDR
/// does not hold.
pub async fn run_form(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
    Query(picked): Query<Picked>,
) -> laravel::Result<Page> {
    let name = named(&name)?;
    // NOTE: a link whose version is no version picks none, and the form starts at the latest.
    let query = query(&cdr, &credential, &name).await?;
    Ok(inertia::render(
        "Queries/StoredQuery/Run",
        props! {
            query => query,
            run => Option::<Part<Ran>>::None,
            picked => picked
                .version
                .and_then(|version| version.parse::<QueryVersion>().ok())
                .map(|version| version.to_string()),
        },
    ))
}

/// The value a parameter's text binds: a JSON number when the text is
/// one, else the text.
// NOTE: ITS-REST 1.1.0 docs/query/Request.md, Query parameters: `query_parameters` maps each name
// to a JSON value, so a number such as a LIMIT is sent as a number.
#[expect(
    clippy::disallowed_types,
    reason = "an AQL parameter's value is ITS-REST-open JSON (QueryParameters)"
)]
fn bound(text: &str) -> serde_json::Value {
    let trimmed = text.trim();
    match serde_json::from_str::<serde_json::Number>(trimmed) {
        Ok(number) => serde_json::Value::Number(number),
        Err(_) => serde_json::Value::String(trimmed.to_owned()),
    }
}

/// `POST /queries/stored/{name}/run`: runs the query at the posted version
/// with the posted parameters and draws one page of its rows.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar or a query the CDR
/// does not hold, and validation with `version` for a version or prefix
/// outside the grammar its mode takes.
pub async fn run(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
    Valid(input): Valid<RunInput>,
) -> laravel::Result<Page> {
    let name = named(&name)?;
    let version = match input.mode {
        Mode::Latest => None,
        Mode::Prefix => match input.version.as_deref().map(str::trim).map(str::parse) {
            Some(Ok(VersionPattern::Major(major))) => Some(VersionPattern::Major(major)),
            Some(Ok(VersionPattern::MajorMinor(major, minor))) => {
                Some(VersionPattern::MajorMinor(major, minor))
            }
            _ => invalid!(version => "prefix"),
        },
        Mode::Exact => {
            let Some(Ok(version)) = input
                .version
                .as_deref()
                .map(str::trim)
                .map(str::parse::<QueryVersion>)
            else {
                invalid!(version => "exact");
            };
            Some(VersionPattern::Exact(version))
        }
    };
    let parameters = input
        .parameters
        .iter()
        .filter_map(|(key, value)| {
            let value = value.as_deref()?.trim();
            (!value.is_empty()).then(|| (key.clone(), bound(value)))
        })
        .collect();
    let size = i64::from(PAGE_ROWS);
    let offset = i64::from(input.page).saturating_mul(size);
    let (query, ran) = futures::join!(
        query(&cdr, &credential, &name),
        cdr.run_stored(&credential, &name, version, parameters, offset, size + 1),
    );
    let request = match version {
        Some(version) => format!(
            "POST /query/{}/{}",
            path_segment(&name),
            path_segment(&version)
        ),
        None => format!("POST /query/{}", path_segment(&name)),
    };
    let run = Part::of("stored query run", ran, |set| {
        Ran::of(set, input.page, PAGE_ROWS, request)
    });
    Ok(inertia::render(
        "Queries/StoredQuery/Run",
        props! { query => query?, run => Some(run), picked => Option::<String>::None },
    ))
}

/// `DELETE /queries/stored/{name}/versions/{version}`: deletes that one
/// version and goes to the list.
///
/// # Errors
/// Fails with a `404` for a name or version outside the grammar, and
/// validation with `cdr`, the failure's code, when the CDR refuses or fails
/// the delete.
pub async fn delete(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((name, version)): Path<(String, String)>,
) -> laravel::Result<Redirect> {
    let name = named(&name)?;
    let Ok(version) = version.parse::<QueryVersion>() else {
        laravel::abort!(404);
    };
    match cdr.delete_stored(&credential, &name, version).await {
        Ok(()) => Ok(Redirect::to("/queries/stored").with(NOTICE, "queryVersionDeleted")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "delete a stored query version", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
