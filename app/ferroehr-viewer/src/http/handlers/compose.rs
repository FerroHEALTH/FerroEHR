// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new composition from the form its template builds:
//! `GET /patients/{ehr_id}/compositions/new` draws the form of the template
//! the `template` query names, and `POST` commits it.
//!
//! The form is built on the server from the template's operational
//! template, and the post is checked against the same form, so the browser
//! names no FLAT key the template does not have. The composer, the facility,
//! the language and the territory come from the person the CDR knows the
//! signed-in user as, the site and the template, never from the post. A refusal from the CDR comes back to
//! the form as the `cdr` error with its status, and the form keeps its
//! input. No value of the form reaches a log line.
//!
//! `GET /patients/{ehr_id}/compositions/{uid}/edit` draws the form of the
//! composition's template filled from the version `uid`, and `PUT
//! /patients/{ehr_id}/compositions/{uid}` saves it as the next version with
//! the chosen lifecycle state, and the change type and the reason as its audit
//! details. A `412`, a newer version saved meanwhile, comes back as the
//! `version` error.

use std::collections::BTreeMap;

use axum::Extension;
use axum::extract::{Path, Query};
use ferrohealth_session::record::Held;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_term::codes::{AuditChangeType, Setting, VersionLifecycleState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::caller::{composer, composer_keys};
use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::cdr::composition::VersionUid;
use crate::cdr::dashboard::Adl;
use crate::cdr::lifecycle::{Stored, next_state, state_of};
use crate::cdr::status::audit_details;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::composition::version_uid;
use crate::http::handlers::lost_answer::{Attempt, InState, Writer, committer};
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::preferences::Locale;
use crate::views::composition::text;
use crate::views::edited::{EditedComposition, Unsaved};
use crate::views::form::Form;
use crate::views::form::faulted::Faulted;
use crate::views::form::refusal::Unwritten;
use crate::views::lifecycle::States;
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
    Extension(held): Extension<Held>,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<TemplateQuery>,
) -> laravel::Result<Page> {
    let template = query
        .template
        .map(|template| template.trim().to_owned())
        .filter(|template| !template.is_empty());
    let (found, caller, templates, form) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.caller(&credential),
        cdr.templates(&credential, Adl::Adl14),
        async {
            match &template {
                Some(template) => Some(cdr.web_template(&credential, template).await),
                None => None,
            }
        },
    );
    let record = header(found)?;
    Ok(inertia::render(
        "Record/NewComposition",
        props! {
            ehrId => ehr_id,
            record => record,
            templates => Part::of("templates", templates, |list| {
                list.into_iter().map(|template| template.template_id).collect::<Vec<_>>()
            }),
            template => template,
            composer => Part::of("caller", caller, |known| {
                composer(known, User::of(&held).as_ref()).and_then(|composer| composer.name)
            }),
            form => form.map(|form| Part::of("template", form, |wt| Form::blank(&wt))),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// A posted field that gives no document, with the code its form names it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
    /// The field, as the form's errors name it.
    pub(super) field: String,
    /// The code.
    pub(super) code: &'static str,
}

impl Refused {
    /// The refusal of `field` with `code`.
    fn new(field: impl Into<String>, code: &'static str) -> Self {
        Self {
            field: field.into(),
            code,
        }
    }
}

/// The form errors of the refusals `all`.
///
/// # Errors
/// Fails validation with each field and its code, always.
pub(super) fn raise<T>(all: impl IntoIterator<Item = Refused>) -> laravel::Result<T> {
    let mut errors = InvalidInput::new();
    for refused in all {
        errors.add(refused.field, refused.code);
    }
    Err(errors.into())
}

/// The care event a new composition records: its start and its setting, as
/// the form posts them.
#[derive(Debug, Clone, Copy)]
pub(super) struct Event<'a> {
    /// The start, an RFC 3339 instant.
    pub(super) start: &'a str,
    /// The setting, a code of the openEHR `setting` group.
    pub(super) setting: &'a str,
}

/// The `ctx/` keys of a composition the user writes now in `form`
/// (Simplified Formats `master06`, "Context Information").
///
/// # Errors
/// Refuses `territory` when the site names none, `composer` for none, `setting` for none or for one the form does not offer, and
/// `start` for a start that is no instant.
pub(super) fn context(
    site: &Site,
    composer: Option<&PartyIdentifiedData>,
    form: &Form,
    event: Event<'_>,
) -> Result<FlatDocument, Refused> {
    let territory = site
        .territory
        .clone()
        .ok_or_else(|| Refused::new("territory", "none"))?;
    let composer = composer.ok_or_else(|| Refused::new("composer", "none"))?;
    let setting =
        Setting::from_code(event.setting).filter(|setting| form.settings.contains(&setting.code()));
    let setting = setting.ok_or_else(|| Refused::new("setting", "setting"))?;
    let start = event
        .start
        .trim()
        .parse::<jiff::Timestamp>()
        .map_err(|_no_instant| Refused::new("start", "start"))?;
    let mut context = FlatDocument::from([
        (
            String::from("ctx/language"),
            FlatValue::Text(form.language.clone()),
        ),
        (String::from("ctx/territory"), FlatValue::Text(territory)),
        (
            String::from("ctx/setting"),
            FlatValue::Text(setting.code().to_owned()),
        ),
        (String::from("ctx/time"), FlatValue::Text(start.to_string())),
    ]);
    context.extend(composer_keys(&form.root, composer));
    if !site.organisation.is_empty() {
        context.insert(
            String::from("ctx/health_care_facility|name"),
            FlatValue::Text(site.organisation.clone()),
        );
    }
    Ok(context)
}

impl From<Unwritten> for Refused {
    fn from(unwritten: Unwritten) -> Self {
        match unwritten {
            Unwritten::Unknown => Self::new("values", "unknown"),
            Unwritten::Value { key, refusal } => Self::new(format!("values.{key}"), refusal.code()),
        }
    }
}

/// The FLAT document of the posted `values` of `form` in `context`.
///
/// # Errors
/// Returns the refusal of the context and that of each value.
pub(super) fn document(
    form: &Form,
    context: Result<FlatDocument, Refused>,
    values: &BTreeMap<String, Option<String>>,
    locale: Locale,
) -> Result<FlatDocument, Vec<Refused>> {
    let (context, mut refused) = match context {
        Ok(context) => (context, Vec::new()),
        Err(refused) => (FlatDocument::new(), vec![refused]),
    };
    match form.document_or_refusals(values, &context, locale) {
        Ok(document) if refused.is_empty() => Ok(document),
        Ok(_without_context) => Err(refused),
        Err(all) => {
            refused.extend(all.into_iter().map(Refused::from));
            Err(refused)
        }
    }
}

/// `POST /patients/{ehr_id}/compositions/new`: commits the form as a new
/// composition and opens it.
///
/// # Errors
/// Fails validation with `template`, `start`, `setting`, `territory`,
/// `composer` or `values` for a form that gives no composition, with
/// `values.{key}` for a value its input or the CDR refuses, with `refused` for
/// a refused place that is no field, and with `cdr`, the failure's code, for any
/// other refusal or failure of the CDR.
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
    let read = futures::try_join!(
        cdr.web_template(&credential, template),
        cdr.caller(&credential),
    );
    let (wt, form, composer) = match read {
        Ok((wt, known)) => {
            let form = Form::blank(&wt);
            (wt, form, composer(known, User::of(&held).as_ref()))
        }
        Err(error) => return refused(CREATE, &error),
    };
    let event = Event {
        start: &input.start,
        setting: &input.setting,
    };
    let context = context(&site, composer.as_ref(), &form, event);
    let document = document(&form, context, &input.values, locale).or_else(raise)?;
    match cdr
        .create_composition(&credential, ehr_id, template, &document)
        .await
    {
        Ok(uid) => Ok(Redirect::to(page(ehr_id, &uid)).with(NOTICE, "compositionCreated")),
        Err(error) => unsaved(CREATE, &error, (&form, &wt), &input.values, &[]),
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
pub(super) struct Edited {
    /// The version id, the one a save replaces.
    uid: String,
    /// The version's trunk number.
    number: Option<u32>,
    /// The composition's name, `None` for a deleted version.
    name: Option<String>,
    /// The template the composition is an instance of, `None` when it
    /// names none or the version is deleted.
    template: Option<String>,
    /// Its lifecycle state, and those the next version may have.
    #[serde(flatten)]
    states: States,
}

impl Edited {
    /// The version `uid` as its form names it.
    pub(super) fn of(uid: &VersionUid, version: &OriginalVersion<Composition>) -> Self {
        Self {
            uid: uid.to_string(),
            number: uid.number().filter(|_| uid.on_branch().is_none()),
            name: version
                .data
                .as_ref()
                .map(|composition| text(&composition.name).to_owned()),
            template: template_of(version),
            states: States::from(state_of(version)),
        }
    }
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
pub(super) struct OpenedForm {
    /// The form, each field with what the stored value brings.
    form: Form,
    /// The text of each input, by its FLAT key.
    filled: BTreeMap<String, String>,
}

impl OpenedForm {
    /// `composition` in the form of its template `wt`, its numbers as
    /// `locale` writes them, `None` when the form does not open it.
    pub(super) fn of(composition: &Composition, wt: &WebTemplate, locale: Locale) -> Option<Self> {
        let now = jiff::Timestamp::now().to_string();
        match EditedComposition::open(composition, wt, &now, locale) {
            Ok(edited) => Some(Self {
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
        }
    }
}

impl std::fmt::Debug for OpenedForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedForm")
            .field("filled", &self.filled.len())
            .finish_non_exhaustive()
    }
}

impl From<Unsaved> for Refused {
    fn from(unsaved: Unsaved) -> Self {
        match unsaved {
            Unsaved::Form(unwritten) => Self::from(unwritten),
            Unsaved::Flat(_) => Self::new("values", "composition"),
            Unsaved::Carry { key: Some(key), .. } => Self::new(format!("values.{key}"), "unplaced"),
            Unsaved::Carry { key: None, .. } => Self::new("values", "unplaced"),
        }
    }
}

/// The template the composition of `version` is an instance of
/// (RM 1.2.0, `LOCATABLE.archetype_details.template_id`).
pub(super) fn template_of(version: &OriginalVersion<Composition>) -> Option<String> {
    let details = version.data.as_ref()?.archetype_details.as_ref()?;
    details.template_id.as_ref().map(|id| id.value.clone())
}

/// The change types a new version offers: amendment, the form's first,
/// and modification (openEHR terminology, group "audit change type").
pub(super) const CHANGE_TYPES: [AuditChangeType; 2] =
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
    let version = version.map(|held| held.original);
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
            |wt| OpenedForm::of(composition, &wt, locale),
        )),
        _ => None,
    };
    let edited = Part::of("composition version", version, |version| {
        Edited::of(&uid, &version)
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
    /// The lifecycle state of the new version, a code of the openEHR
    /// "version lifecycle state" group.
    #[validate(required.message("lifecycle"))]
    lifecycle: String,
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
/// `changeType` for a change type the form does not offer, `lifecycle` for a
/// state the version after `uid` cannot have, `reason` for a reason no header
/// carries, `template` for a version of no template,
/// `values` or `values.{key}` for a form that gives no document, `version`
/// when a newer version was saved since the form was drawn, `values.{key}`
/// with `unlisted` or `refused` when the CDR refuses that value, `refused` for a
/// refused place that is no field, and `cdr` for any other refusal or failure of the
/// CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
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
    let reason = input.reason.trim();
    let Ok(audit) = audit_details(change.code(), reason) else {
        invalid!(reason => "reasonText");
    };
    let version = cdr
        .composition_version(&credential, ehr_id, &uid)
        .await
        .or_else(|error| refused(WRITE, &error))?
        .original;
    let Some(state) = next_state(state_of(&version), &input.lifecycle) else {
        invalid!(lifecycle => "lifecycle");
    };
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
    let edited = edited.with_draft(state == VersionLifecycleState::Incomplete);
    let next = edited
        .next_or_refusals(&input.values, &wt)
        .or_else(|all| raise(all.into_iter().map(Refused::from)))?;
    let sent = cdr
        .update_composition(&credential, ehr_id, &uid, &next, state, &audit)
        .await;
    let saved = match sent {
        Ok(saved) => saved,
        Err(error) => {
            let attempt = Attempt {
                by: committer(&held, &provider),
                replaces: &uid.to_string(),
                change,
                reason: Some(reason),
            };
            let landed = attempt
                .landed(
                    &error,
                    &InState::sent(&next, state),
                    cdr.revision_history(&credential, ehr_id, uid.object()),
                    |version| committed(&cdr, &credential, ehr_id, version),
                )
                .await;
            match landed.and_then(|version| version.parse().ok()) {
                Some(saved) => saved,
                None => {
                    let kept = edited.unlisted(&input.values);
                    return unsaved(WRITE, &error, (edited.form(), &wt), &input.values, &kept);
                }
            }
        }
    };
    Ok(Redirect::to(page(ehr_id, &saved)).with(NOTICE, "compositionSaved"))
}

/// The form errors of a composition the CDR refused: for a `422` `unlisted` at
/// each of `kept`, the stored values its template does not allow, `refused` at
/// each field the CDR names, and as `refused` beside `cdr` the names of the places
/// that are no field; else as [`refused`].
///
/// NOTE: our own design (#8276, #8761), the CDR judges the whole composition, so such a value
/// stops the save of any other field.
fn unsaved<T>(
    write: &'static str,
    error: &CdrError,
    (form, wt): (&Form, &WebTemplate),
    values: &BTreeMap<String, Option<String>>,
    kept: &[&str],
) -> laravel::Result<T> {
    if error.refused() != Some(StatusCode::UNPROCESSABLE_ENTITY) {
        return refused(write, error);
    }
    let told = form.faulted(&wt.tree, &error.faults(), values);
    let mut errors = InvalidInput::new();
    for key in kept {
        errors.add(format!("values.{key}"), "unlisted");
    }
    for field in form
        .fields()
        .filter(|field| told.fields.contains(&field.key))
    {
        let is_kept = field
            .all_inputs()
            .any(|input| kept.contains(&input.key.as_str()));
        if !is_kept {
            errors.add(format!("values.{}", field.first_key()), "refused");
        }
    }
    if !told.places.is_empty() {
        errors.add("cdr", error.failure().to_string());
        errors.add("refused", told.places.join("; "));
    }
    if kept.is_empty() && told == Faulted::default() {
        return refused(write, error);
    }
    tracing::warn!(
        write,
        fields = told.fields.len(),
        places = told.places.len(),
        "the CDR refused a composition"
    );
    Err(errors.into())
}

/// The composition the version `version` of the record `ehr_id` holds, in
/// its state.
async fn committed(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    version: String,
) -> Result<InState<Composition>, CdrError> {
    let uid: VersionUid = version.parse().map_err(|_no_version_id| CdrError::Shape)?;
    let version = cdr
        .composition_version(credential, ehr_id, &uid)
        .await?
        .original;
    let state = state_of(&version);
    InState::held(Stored {
        content: version.data,
        state,
    })
}
