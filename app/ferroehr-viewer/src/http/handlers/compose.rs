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
//!
//! `GET /patients/{ehr_id}/compositions/{uid}/edit` draws the form of the
//! composition's template filled from the version `uid`, and `PUT
//! /patients/{ehr_id}/compositions/{uid}` saves it as the next version with
//! the chosen change type and the reason as its audit details. A `412`, a
//! newer version saved meanwhile, comes back as the `version` error.

use std::collections::BTreeMap;

use axum::Extension;
use axum::extract::{Path, Query};
use ferrohealth_session::record::Held;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::{AuditChangeType, Setting};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::cdr::composition::VersionUid;
use crate::cdr::dashboard::TemplateKind;
use crate::cdr::status::audit_details;
use crate::cdr::{Cdr, CdrError};
use crate::config::Site;
use crate::http::handlers::composition::version_uid;
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::preferences::Locale;
use crate::views::composition::text;
use crate::views::edited::{EditedComposition, Unsaved};
use crate::views::form::{Form, Unwritten};
use crate::views::part::Part;
use crate::views::user::{Signed, User};

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/compositions/new", new);
    route.post("/patients/{ehr_id}/compositions/new", create);
    route.put("/patients/{ehr_id}/compositions/{uid}", update);
    route.get("/patients/{ehr_id}/compositions/{uid}/edit", edit);
}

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
    locale: Locale,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<NewCompositionInput>,
) -> laravel::Result<Redirect> {
    const CREATE: &str = "commit a composition";
    let template = input.template.trim();
    let form = match cdr.web_template(&credential, template).await {
        Ok(wt) => Form::of(&wt),
        Err(error) => return refused(CREATE, &error),
    };
    let context = context(&site, User::of(&held).as_ref(), &form.language, &input)?;
    let document = match form.document(&input.values, context, locale) {
        Ok(document) => document,
        Err(error) => return unwritten(error),
    };
    match cdr
        .create_composition(&credential, ehr_id, template, &document)
        .await
    {
        Ok(uid) => Ok(Redirect::to(page(ehr_id, &uid)).with(NOTICE, "compositionCreated")),
        Err(error) => refused(CREATE, &error),
    }
}

/// The page of the composition version `uid` of the record `ehr_id`.
fn page(ehr_id: Uuid, uid: &VersionUid) -> String {
    format!("/patients/{ehr_id}/compositions/{uid}")
}

/// The form error of the write `write` the CDR refused or failed: a `412` is
/// a newer version saved since the form was drawn, anything else the
/// failure's code as `cdr`.
fn refused<T>(write: &'static str, error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}

/// A version of a composition as its edit page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Edited {
    /// The version id, the one a save replaces.
    uid: String,
    /// The version's trunk number.
    number: Option<u32>,
    /// The composition's name, `None` for a deleted version.
    name: Option<String>,
    /// The template the composition is an instance of, `None` when it
    /// names none or the version is deleted.
    template: Option<String>,
}

impl std::fmt::Debug for Edited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Edited")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// The form of a version and the text each of its inputs holds.
#[derive(Clone, Serialize)]
struct OpenedForm {
    /// The form, each field with what the stored value brings.
    form: Form,
    /// The text of each input, by its FLAT key.
    filled: BTreeMap<String, String>,
}

impl std::fmt::Debug for OpenedForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedForm")
            .field("filled", &self.filled.len())
            .finish_non_exhaustive()
    }
}

/// The form error of a changed form that gives no next version.
fn unsaved<T>(error: Unsaved) -> laravel::Result<T> {
    match error {
        Unsaved::Form(error) => unwritten(error),
        Unsaved::Flat(_) => invalid!(values => "composition"),
        Unsaved::Carry { key: Some(key), .. } => {
            invalid!(format!("values.{key}") => "unplaced")
        }
        Unsaved::Carry { key: None, .. } => invalid!(values => "unplaced"),
    }
}

/// The template the composition of `version` is an instance of
/// (RM 1.2.0, `LOCATABLE.archetype_details.template_id`).
fn template_of(version: &OriginalVersion<Composition>) -> Option<String> {
    let details = version.data.as_ref()?.archetype_details.as_ref()?;
    details.template_id.as_ref().map(|id| id.value.clone())
}

/// The change types a new version offers: amendment, the form's first,
/// and modification (openEHR terminology, group "audit change type").
const CHANGE_TYPES: [AuditChangeType; 2] =
    [AuditChangeType::Amendment, AuditChangeType::Modification];

/// `GET /patients/{ehr_id}/compositions/{uid}/edit`: the form of the
/// composition's template, filled from the version `uid`.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id, or the CDR holds no such
/// EHR or version.
pub async fn edit(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    locale: Locale,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
) -> laravel::Result<Page> {
    let uid = version_uid(&uid)?;
    let (head, version) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.composition_version(&credential, ehr_id, &uid),
    );
    let record = header(head)?;
    if let Err(CdrError::Status {
        status: StatusCode::NOT_FOUND,
        ..
    }) = &version
    {
        laravel::abort!(404);
    }
    let template = version.as_ref().ok().and_then(template_of);
    let composition = version
        .as_ref()
        .ok()
        .and_then(|version| version.data.as_ref());
    let now = jiff::Timestamp::now().to_string();
    let form = match (&template, composition) {
        (Some(template), Some(composition)) => Some(Part::of(
            "template",
            cdr.web_template(&credential, template).await,
            |wt| match EditedComposition::open(composition, &wt, &now, locale) {
                Ok(edited) => Some(OpenedForm {
                    form: edited.form().clone(),
                    filled: edited.filled(),
                }),
                Err(error) => {
                    tracing::warn!(
                        kind = error.kind(),
                        "a composition does not open in the form of its template"
                    );
                    None
                }
            },
        )),
        _ => None,
    };
    let edited = Part::of("composition version", version, |version| Edited {
        uid: uid.to_string(),
        number: uid.number(),
        name: version
            .data
            .as_ref()
            .map(|composition| text(&composition.name).to_owned()),
        template: template.clone(),
    });
    Ok(inertia::render(
        "Record/CompositionEdit",
        props! {
            ehrId => ehr_id,
            record => record,
            version => edited,
            form => form,
            changeTypes => CHANGE_TYPES.map(AuditChangeType::code),
            now => now,
        },
    ))
}

/// A new version of a composition as its form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct NewVersionInput {
    /// The change type, a code of the openEHR "audit change type" group.
    #[validate(required.message("changeType"))]
    change_type: String,
    /// Why the composition changes, the version's audit description.
    // NOTE: ITS-REST 1.1.0 overview, "openehr-audit-details": the reason travels as a quoted
    // header value, which ends at a double quote and carries visible ASCII as text.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength"),
        regex(r"\A[ !#-~]*\z").message("reasonText")
    )]
    reason: String,
    /// Each input's text, by its FLAT key.
    #[serde(default)]
    values: BTreeMap<String, Option<String>>,
}

impl std::fmt::Debug for NewVersionInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewVersionInput")
            .field("change_type", &self.change_type)
            .field("values", &self.values.len())
            .finish_non_exhaustive()
    }
}

/// `PUT /patients/{ehr_id}/compositions/{uid}`: saves the form as the
/// version after `uid` and opens it.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id. Fails validation with
/// `changeType` for a change type the form does not offer, `reason` for a
/// reason no header carries, `template` for a version of no template,
/// `values` or `values.{key}` for a form that gives no document, `version`
/// when a newer version was saved since the form was drawn, and `cdr` for
/// any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    locale: Locale,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
    Valid(input): Valid<NewVersionInput>,
) -> laravel::Result<Redirect> {
    const WRITE: &str = "save a composition version";
    let uid = version_uid(&uid)?;
    let Some(change) = CHANGE_TYPES
        .into_iter()
        .find(|change| change.code() == input.change_type.trim())
    else {
        invalid!(changeType => "changeType");
    };
    let Ok(audit) = audit_details(change.code(), input.reason.trim()) else {
        invalid!(reason => "reasonText");
    };
    let version = cdr
        .composition_version(&credential, ehr_id, &uid)
        .await
        .or_else(|error| refused(WRITE, &error))?;
    let Some(template) = template_of(&version) else {
        invalid!(template => "none");
    };
    let Some(composition) = version.data else {
        invalid!(template => "none");
    };
    let wt = match cdr.web_template(&credential, &template).await {
        Ok(wt) => wt,
        Err(error) => return refused(WRITE, &error),
    };
    let now = jiff::Timestamp::now().to_string();
    let Ok(edited) = EditedComposition::open(&composition, &wt, &now, locale) else {
        invalid!(values => "unopened");
    };
    let next = edited.next(&input.values, &wt).or_else(unsaved)?;
    match cdr
        .update_composition(&credential, ehr_id, &uid, &next, &audit)
        .await
    {
        Ok(saved) => Ok(Redirect::to(page(ehr_id, &saved)).with(NOTICE, "compositionSaved")),
        Err(error) => refused(WRITE, &error),
    }
}
