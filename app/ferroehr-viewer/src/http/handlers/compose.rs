// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new composition from the form its template builds:
//! `GET /patients/{ehr_id}/compositions/new` draws the form of the template
//! the `template` query names, and `POST` commits it.
//!
//! The form is built on the server from the template's operational
//! template, and the post is checked against the same form, so the browser
//! names no FLAT key the template does not have. The composer, the facility,
//! the language and the territory come from the signed-in user, the site and
//! the template, never from the post. A refusal from the CDR comes back to
//! the form as the `cdr` error with its status, and the form keeps its
//! input. No value of the form reaches a log line.

use std::collections::BTreeMap;

use axum::Extension;
use axum::extract::{Path, Query};
use ferrohealth_session::record::Held;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_term::codes::Setting;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::cdr::composition::VersionUid;
use crate::cdr::dashboard::TemplateKind;
use crate::cdr::{Cdr, CdrError};
use crate::config::Site;
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::form::{Form, Unwritten};
use crate::views::part::Part;
use crate::views::user::{Signed, User};

/// The template a new composition's form is built from.
#[derive(Debug, Deserialize)]
pub struct TemplateQuery {
    /// The template id; absent until the user picks one.
    template: Option<String>,
}

/// The care settings the form offers, each by its code in the openEHR
/// terminology's `setting` group.
#[derive(Debug, Serialize)]
struct Settings {
    /// The code the form starts on: `238` other care, the setting master06
    /// writes when a client names none.
    chosen: &'static str,
    /// Every code of the group.
    codes: Vec<&'static str>,
}

impl Settings {
    fn all() -> Self {
        Self {
            chosen: Setting::OtherCare.code(),
            codes: Setting::ALL.iter().map(|setting| setting.code()).collect(),
        }
    }
}

/// A new composition as its form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct NewCompositionInput {
    /// The template the form was built from.
    #[validate(required.message("template"))]
    template: String,
    /// The start of the care event, an RFC 3339 instant.
    #[validate(required.message("start"))]
    start: String,
    /// The care setting, a code of the openEHR `setting` group.
    #[validate(required.message("setting"))]
    setting: String,
    /// Each input's text, by its FLAT key.
    #[serde(default)]
    values: BTreeMap<String, Option<String>>,
}

impl std::fmt::Debug for NewCompositionInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewCompositionInput")
            .field("template", &self.template)
            .field("values", &self.values.len())
            .finish_non_exhaustive()
    }
}

/// `GET /patients/{ehr_id}/compositions/new`: the template list and, once
/// one is picked, the form it builds.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn new(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<TemplateQuery>,
) -> laravel::Result<Page> {
    let template = query
        .template
        .map(|template| template.trim().to_owned())
        .filter(|template| !template.is_empty());
    let (head, templates, form) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.templates(&credential, TemplateKind::Adl14),
        async {
            match &template {
                Some(template) => Some(cdr.web_template(&credential, template).await),
                None => None,
            }
        },
    );
    let record = header(head)?;
    Ok(inertia::render(
        "Record/NewComposition",
        props! {
            ehrId => ehr_id,
            record => record,
            templates => Part::of("templates", templates, |list| {
                list.into_iter().map(|template| template.template_id).collect::<Vec<_>>()
            }),
            template => template,
            form => form.map(|form| Part::of("template", form, |wt| Form::of(&wt))),
            settings => Settings::all(),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The `ctx/` keys of a composition the user writes now (Simplified
/// Formats `master06`, "Context Information").
///
/// # Errors
/// Fails validation with `territory` when the site names none, `composer`
/// when the user has no name, `setting` for a code of no setting, and
/// `start` for a start that is no instant.
fn context(
    site: &Site,
    user: Option<&User>,
    language: &str,
    input: &NewCompositionInput,
) -> laravel::Result<FlatDocument> {
    let Some(territory) = site.territory.clone() else {
        invalid!(territory => "none");
    };
    let Some(composer) = user.and_then(|user| user.name.clone()) else {
        invalid!(composer => "none");
    };
    let Some(setting) = Setting::from_code(&input.setting) else {
        invalid!(setting => "setting");
    };
    let Ok(start) = input.start.trim().parse::<jiff::Timestamp>() else {
        invalid!(start => "start");
    };
    let mut context = FlatDocument::from([
        (
            String::from("ctx/language"),
            FlatValue::Text(language.to_owned()),
        ),
        (String::from("ctx/territory"), FlatValue::Text(territory)),
        (String::from("ctx/composer_name"), FlatValue::Text(composer)),
        (
            String::from("ctx/setting"),
            FlatValue::Text(setting.code().to_owned()),
        ),
        (String::from("ctx/time"), FlatValue::Text(start.to_string())),
    ]);
    if !site.organisation.is_empty() {
        context.insert(
            String::from("ctx/health_care_facility|name"),
            FlatValue::Text(site.organisation.clone()),
        );
    }
    Ok(context)
}

/// The form error of a posted form that gives no FLAT document.
fn unwritten<T>(unwritten: Unwritten) -> laravel::Result<T> {
    match unwritten {
        Unwritten::Unknown => invalid!(values => "unknown"),
        Unwritten::Value { key, refusal } => invalid!(format!("values.{key}") => refusal.code()),
    }
}

/// `POST /patients/{ehr_id}/compositions/new`: commits the form as a new
/// composition and opens it.
///
/// # Errors
/// Fails validation with `template`, `start`, `setting`, `territory`,
/// `composer` or `values` for a form that gives no composition, with
/// `values.{key}` for a value its input refuses, and with `cdr`, the
/// failure's code, for any refusal or failure of the CDR.
pub async fn create(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Extension(held): Extension<Held>,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<NewCompositionInput>,
) -> laravel::Result<Redirect> {
    let template = input.template.trim();
    let form = match cdr.web_template(&credential, template).await {
        Ok(wt) => Form::of(&wt),
        Err(error) => return refused(&error),
    };
    let context = context(&site, User::of(&held).as_ref(), &form.language, &input)?;
    let document = match form.document(&input.values, context) {
        Ok(document) => document,
        Err(error) => return unwritten(error),
    };
    match cdr
        .create_composition(&credential, ehr_id, template, &document)
        .await
    {
        Ok(uid) => Ok(Redirect::to(page(ehr_id, &uid)).with(NOTICE, "compositionCreated")),
        Err(error) => refused(&error),
    }
}

/// The page of the composition version `uid` of the record `ehr_id`.
fn page(ehr_id: Uuid, uid: &VersionUid) -> String {
    format!("/patients/{ehr_id}/compositions/{uid}")
}

/// The `cdr` form error of a write the CDR refused or failed: the failure's
/// code, its kind and its status.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "commit a composition", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}
