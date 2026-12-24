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
use crate::views::aql::check;
use crate::views::part::Part;
use crate::views::result::{Paging, Ran};
use crate::views::stored::{Detail, listed};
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
pub(crate) fn named(name: &str) -> laravel::Result<QualifiedQueryName> {
    match name.parse() {
        Ok(name) => Ok(name),
        Err(_) => laravel::abort!(404),
    }
}

/// The version pattern a run in `mode` with the posted `version` sends; none
/// for the latest.
///
/// # Errors
/// Fails validation with `version` for one outside the grammar `mode` takes.
pub(crate) fn pattern(
    mode: Mode,
    version: Option<&str>,
) -> laravel::Result<Option<VersionPattern>> {
    // NOTE: ITS-REST 1.1.0, Query API, version: text that is no version pattern is refused below, in the words of its mode.
    let posted = version.and_then(|version| version.trim().parse::<VersionPattern>().ok());
    match (mode, posted) {
        (Mode::Latest, _) => Ok(None),
        (
            Mode::Prefix,
            Some(posted @ (VersionPattern::Major(_) | VersionPattern::MajorMinor(..))),
        )
        | (Mode::Exact, Some(posted @ VersionPattern::Exact(_))) => Ok(Some(posted)),
        (Mode::Prefix, _) => invalid!(version => "prefix"),
        (Mode::Exact, _) => invalid!(version => "exact"),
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

/// `POST /queries/stored/{name}/run`: runs the query at the posted version
/// with the posted parameters and draws one page of its rows.
///
/// # Errors
/// Fails with a `404` for a name outside the grammar or a query the CDR
/// does not hold, and validation with `version` for a version or prefix
/// outside the grammar its mode takes or that no version matches.
pub async fn run(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(name): Path<String>,
    Valid(input): Valid<RunInput>,
) -> laravel::Result<Page> {
    let name = named(&name)?;
    let version = pattern(input.mode, input.version.as_deref())?;
    let query = query(&cdr, &credential, &name).await?;
    let checked = if let Part::Read { value } = &query {
        let Some(revision) = value.reached(version) else {
            invalid!(version => "none");
        };
        Some(check(&revision.aql))
    } else {
        None
    };
    // NOTE: ITS-REST 1.1.0 query/Request.md: `fetch` "cannot be combined with AQL-top"; the text is
    // silent on `LIMIT`, whose rows the CDR pages.
    let paging = if checked.as_ref().is_some_and(|checked| checked.topped) {
        Paging::whole()
    } else {
        Paging::page(input.page)
    };
    let parameters = crate::cdr::query::parameters(&input.parameters);
    let ran = cdr
        .run_stored(&credential, &name, version, parameters, paging.window)
        .await;
    let request = match version {
        Some(version) => format!(
            "POST /query/{}/{}",
            path_segment(&name),
            path_segment(&version)
        ),
        None => format!("POST /query/{}", path_segment(&name)),
    };
    let run = Part::of("stored query run", ran, |set| {
        Ran::of(set, paging, request, checked.as_ref())
    });
    Ok(inertia::render(
        "Queries/StoredQuery/Run",
        props! { query => query, run => Some(run), picked => Option::<String>::None },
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
