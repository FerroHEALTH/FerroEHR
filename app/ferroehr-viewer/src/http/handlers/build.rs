// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The query builder: `GET /queries/build` lists the templates and, with
//! `?template=`, the data points of one; `POST /queries/build` runs the AQL
//! the page wrote from them.
//!
//! The page writes the AQL, every value it compares a query parameter, and
//! the run checks it with the CDR's own parser before it is sent. The values
//! travel in the request body, never an address, and no line of the AQL or
//! a value reaches a log.

use std::collections::BTreeMap;

use axum::extract::Query;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::dashboard::TemplateKind;
use crate::cdr::{Cdr, Credential};
use crate::http::handlers::aql::{Answered, answer};
use crate::views::aql::{Named, check};
use crate::views::build::{Built, Template};
use crate::views::part::Part;
use crate::views::result::Ran;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/queries/build", show);
    route.post("/queries/build", run);
}

/// The template the builder starts from: `?template={template_id}`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Picked {
    /// The template id; none shows the list alone.
    pub template: Option<String>,
}

/// A run as the builder posts it: the template it was written from, the
/// AQL and the values of its parameters.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct RunInput {
    /// The template the AQL was written from.
    #[validate(required.message("template"))]
    template: String,
    /// The AQL the page wrote.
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

/// The builder's page for `template`, with the templates, its data points
/// and a run of the AQL written from them.
async fn builder(
    cdr: &Cdr,
    credential: &Credential,
    template: Option<String>,
    run: Option<Part<Ran>>,
    patients: Option<Part<Vec<Named>>>,
) -> Page {
    let templates = cdr.templates(credential, TemplateKind::Adl14);
    let built = async {
        match template.as_deref() {
            Some(id) => Some(cdr.web_template(credential, id).await),
            None => None,
        }
    };
    let (templates, built) = futures::join!(templates, built);
    let templates = Part::of("templates", templates, |list| {
        let mut templates: Vec<Template> = list.into_iter().map(Template::from).collect();
        templates.sort_by(|a, b| a.id.cmp(&b.id));
        templates
    });
    let built = built.map(|read| Part::of("web template", read, Built::from));
    inertia::render(
        "Queries/Build",
        props! {
            templates => templates,
            template => template,
            built => built,
            run => run,
            patients => patients,
        },
    )
}

/// `GET /queries/build`: the templates and, for a picked one, its data
/// points.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(picked): Query<Picked>,
) -> Page {
    builder(&cdr, &credential, picked.template, None, None).await
}

/// `POST /queries/build`: checks the AQL the page wrote and, when it is
/// valid, runs it with the posted values and draws one page of its rows.
pub async fn run(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<RunInput>,
) -> Page {
    let checked = check(&input.aql);
    let answered = if checked.diagnostics.is_empty() {
        Some(
            answer(
                &cdr,
                &credential,
                &input.aql,
                &checked,
                &input.parameters,
                input.page,
            )
            .await,
        )
    } else {
        None
    };
    let (run, patients) = match answered {
        Some(Answered { run, patients }) => (Some(run), patients),
        None => (None, None),
    };
    builder(&cdr, &credential, Some(input.template), run, patients).await
}
