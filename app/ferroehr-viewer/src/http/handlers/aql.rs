// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The AQL page: `GET /queries/aql` is the editor, `POST /queries/aql/check`
//! checks a text as the user writes it, `POST /queries/aql` runs it, and
//! `PUT /queries/stored` saves it as a stored query.
//!
//! The AQL and the values of its parameters travel in request bodies, never
//! an address, and no line of either reaches a log.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Query;
use futures::{StreamExt as _, stream};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_its::rest::client::path_segment;
use openehr_its::rest::generated::query::ResultSet;
use openehr_its::rest::stored_query::{QualifiedQueryName, QueryVersion};
use uuid::Uuid;

use crate::cdr::query::parameters;
use crate::cdr::record_subject::RecordSubject;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::aql::{Checked, Named, check};
use crate::views::part::Part;
use crate::views::result::{Paging, Ran};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/queries/aql", show);
    route.post("/queries/aql", run);
    route.post("/queries/aql/check", check_text);
    route.put("/queries/stored", save);
}

/// The patient lookups a page of rows runs at once.
const AT_ONCE: usize = 8;

/// The stored query a link opens in the editor:
/// `?from={qualified_query_name}[&version=major.minor.patch]`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Opened {
    /// The stored query whose AQL the editor starts with.
    pub from: Option<String>,
    /// Its version; none is its latest.
    pub version: Option<String>,
}

/// An AQL text as the editor posts it for a check.
#[laravel::input]
#[validate(anyone)]
pub struct CheckInput {
    /// The AQL.
    #[validate(max_length(100_000).message("long"))]
    aql: Option<String>,
}

impl std::fmt::Debug for CheckInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckInput").finish_non_exhaustive()
    }
}

/// A run as the editor posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct RunInput {
    /// The AQL.
    #[validate(required.message("required"), max_length(100_000).message("long"))]
    aql: String,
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
            .field("parameters", &self.parameters.len())
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

/// A stored query as the save dialog posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct SaveInput {
    /// The namespace, a reverse domain name; none stores the name alone.
    namespace: Option<String>,
    /// The query name.
    #[validate(required.message("name"))]
    name: String,
    /// The version, `major.minor.patch`.
    #[validate(required.message("version"))]
    version: String,
    /// The AQL.
    #[validate(required.message("required"), max_length(100_000).message("long"))]
    aql: String,
}

impl std::fmt::Debug for SaveInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveInput")
            .field("name", &self.name)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// The page of the editor holding `aql`, with its check, a run and the
/// patients the run names.
fn editor(aql: String, run: Option<Part<Ran>>, patients: Option<Part<Vec<Named>>>) -> Page {
    let checked = check(&aql);
    inertia::render(
        "Queries/Aql",
        props! {
            aql => aql,
            checked => checked,
            run => run,
            patients => patients,
        },
    )
}

/// `GET /queries/aql`: the editor, empty or holding the stored query a link
/// opens.
///
/// # Errors
/// Fails with a `404` for a stored query outside the grammar or one the CDR
/// does not hold at that version.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(opened): Query<Opened>,
) -> laravel::Result<Page> {
    let Some(from) = opened.from else {
        return Ok(editor(String::new(), None, None));
    };
    let Ok(name) = from.parse::<QualifiedQueryName>() else {
        laravel::abort!(404);
    };
    let wanted = match opened.version.as_deref().map(str::parse::<QueryVersion>) {
        None => None,
        Some(Ok(version)) => Some(version),
        Some(Err(_)) => laravel::abort!(404),
    };
    match cdr.stored_query(&credential, &name).await {
        Ok(versions) => {
            let picked = versions
                .into_iter()
                .find(|query| wanted.is_none_or(|version| query.version == version));
            match picked {
                Some(query) => Ok(editor(query.q, None, None)),
                None => laravel::abort!(404),
            }
        }
        Err(error) => Ok(editor(
            String::new(),
            Some(Part::of(
                "stored query",
                Err::<Ran, _>(error),
                std::convert::identity,
            )),
            None,
        )),
    }
}

/// `POST /queries/aql/check`: the check of the posted AQL with the CDR's own
/// parser, its diagnostics and its parameters.
pub async fn check_text(Valid(input): Valid<CheckInput>) -> Json<Checked> {
    Json(check(input.aql.as_deref().unwrap_or_default()))
}

/// The EHR ids the columns of `set` whose path ends in `ehr_id/value` hold,
/// each once, in the order they first appear.
// NOTE: openEHR RM 1.1.0, EHR.ehr_id: an AQL path to `ehr_id/value` selects the EHR id, the one
// column a result names a patient by.
fn ehr_ids(set: &ResultSet) -> Vec<Uuid> {
    let named: BTreeSet<usize> = set
        .columns
        .iter()
        .flatten()
        .enumerate()
        .filter(|(_, column)| {
            column
                .path
                .as_deref()
                .is_some_and(|path| path.ends_with("ehr_id/value"))
        })
        .map(|(index, _)| index)
        .collect();
    let mut ids: Vec<Uuid> = Vec::new();
    for row in &set.rows {
        for (index, cell) in row.iter().enumerate() {
            // NOTE: a cell that holds no UUID legitimately names no patient.
            let id = named
                .contains(&index)
                .then(|| cell.as_str().and_then(|text| Uuid::parse_str(text).ok()))
                .flatten();
            if let Some(id) = id.filter(|id| !ids.contains(id)) {
                ids.push(id);
            }
        }
    }
    ids
}

/// The patients `ids` name, as far as the CDR names them to the user.
///
/// An administrator reads them from the patient list, and a user the list is
/// refused to reads each as the head of its record is. A record that refuses
/// the user leaves its own patient out and no other; any other failure fails
/// the whole part.
pub(crate) async fn named<P: From<RecordSubject>>(
    cdr: &Cdr,
    credential: &Credential,
    ids: Vec<Uuid>,
) -> Part<Vec<P>> {
    let mut ids = ids.into_iter();
    let Some(first) = ids.next() else {
        return Part::Read { value: Vec::new() };
    };
    let listed = |id| async move {
        let row = cdr.listed(credential, id).await?;
        Ok::<_, CdrError>(row.map(RecordSubject::from))
    };
    // The first patient tells whether the list is the user's to read, so a page asks it in vain once.
    let answer = listed(first).await;
    let apart = answer
        .as_ref()
        .is_err_and(|error| error.refused() == Some(StatusCode::FORBIDDEN));
    let first = if apart {
        cdr.record(credential, first).await
    } else {
        answer
    };
    let rest: Vec<_> = stream::iter(ids)
        .map(|id| async move {
            if apart {
                cdr.record(credential, id).await
            } else {
                listed(id).await
            }
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    let mut people = Vec::new();
    for read in std::iter::once(first).chain(rest) {
        match read {
            Ok(Some(patient)) => people.push(P::from(patient)),
            Ok(None) => {}
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => {
                tracing::warn!(read = "a patient a result names", status = ?error.refused(), "the CDR refused a read");
            }
            Err(error) => {
                return Part::of(
                    "patients a result names",
                    Err(error),
                    std::convert::identity,
                );
            }
        }
    }
    Part::Read { value: people }
}

/// The run of a query and the patients its rows name.
pub(crate) struct Answered {
    /// One page of the rows, or the failure of the run.
    pub(crate) run: Part<Ran>,
    /// The patients the rows name by EHR id, when they name any.
    pub(crate) patients: Option<Part<Vec<Named>>>,
}

/// Runs `aql`, checked as `checked`, with the values of `fields` and reads
/// page `page` of its rows with the patients they name; a query that
/// carries its own window answers one page.
pub(crate) async fn answer(
    cdr: &Cdr,
    credential: &Credential,
    aql: &str,
    checked: &Checked,
    fields: &BTreeMap<String, Option<String>>,
    page: u32,
) -> Answered {
    let paging = if checked.windowed {
        Paging::whole()
    } else {
        Paging::page(page)
    };
    let ran = cdr
        .run_aql(credential, aql, parameters(fields), paging.window)
        .await;
    let patients = match &ran {
        Ok(set) => {
            let ids = ehr_ids(set);
            if ids.is_empty() {
                None
            } else {
                Some(named(cdr, credential, ids).await)
            }
        }
        Err(_) => None,
    };
    let run = Part::of("AQL run", ran, |set| {
        Ran::of(set, paging, String::from("POST /query/aql"), Some(checked))
    });
    Answered { run, patients }
}

/// `POST /queries/aql`: checks the posted AQL and, when it is valid, runs it
/// with the posted parameters and draws one page of its rows with the
/// patients they name.
pub async fn run(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<RunInput>,
) -> Page {
    let checked = check(&input.aql);
    if !checked.diagnostics.is_empty() {
        return editor(input.aql, None, None);
    }
    let answered = answer(
        &cdr,
        &credential,
        &input.aql,
        &checked,
        &input.parameters,
        input.page,
    )
    .await;
    editor(input.aql, Some(answered.run), answered.patients)
}

/// `PUT /queries/stored`: saves the posted AQL as a new version of a stored
/// query and opens it.
///
/// # Errors
/// Fails validation with `name` for a name outside the grammar or the
/// reserved `aql`, with `version` for a version outside `major.minor.patch`
/// or one the CDR already holds, with `aql` for AQL the CDR refuses, and with
/// `cdr` for any other refusal or failure.
pub async fn save(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<SaveInput>,
) -> laravel::Result<Redirect> {
    let namespace = input
        .namespace
        .as_deref()
        .map(str::trim)
        .filter(|namespace| !namespace.is_empty());
    let Ok(name) = QualifiedQueryName::new(namespace, input.name.trim()) else {
        invalid!(name => "grammar");
    };
    if name.check_registrable().is_err() {
        invalid!(name => "reserved");
    }
    let Ok(version) = input.version.trim().parse::<QueryVersion>() else {
        invalid!(version => "grammar");
    };
    match cdr
        .store_query(&credential, &name, version, &input.aql)
        .await
    {
        Ok(()) => Ok(
            Redirect::to(format!("/queries/stored/{}", path_segment(&name)))
                .with(NOTICE, "querySaved"),
        ),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "save a stored query", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            match error.refused() {
                Some(StatusCode::CONFLICT) => invalid!(version => "taken"),
                Some(StatusCode::BAD_REQUEST) => invalid!(aql => "refused"),
                _ => invalid!(cdr => failure.to_string()),
            }
        }
    }
}
