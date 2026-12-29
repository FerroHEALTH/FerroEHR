// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Several changes of a record as one contribution.
//!
//! `GET /patients/{ehr_id}/contributions/new` draws the page and, for a
//! `template`, a `version` or a `status` in its query, the form one change
//! is staged in; `POST /patients/{ehr_id}/contributions` commits the staged
//! changes.
//!
//! The browser holds the staged changes until the commit, and the server
//! keeps none. Each composition is checked against the form its template
//! builds, as a composition committed alone is. A refusal of a change comes
//! back under `changes.{index}`, and one of the whole contribution as
//! `version` or `cdr`; the page keeps every staged change. No value of a
//! change reaches a log line.

use std::collections::{BTreeMap, BTreeSet};

use axum::Extension;
use axum::extract::{Path, Query};
use ferrohealth_session::record::Held;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use openehr_its::json::to_canonical_value;
use openehr_its::rest::generated::ehr::{NewContribution, Versionable};
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::caller::{composer, named};
use crate::cdr::composition::VersionUid;
use crate::cdr::compositions::{Listed, Narrowing};
use crate::cdr::contribute::{Audit, Change, Provider, composition};
use crate::cdr::dashboard::Adl;
use crate::cdr::lifecycle::{chosen_or_kept, next_state, state_of};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::compose::{
    CHANGE_TYPES, Edited, Event, OpenedForm, Refused, context, document, raise, template_of,
};
use crate::http::handlers::composition::version_uid;
use crate::http::handlers::lost_answer::committer;
use crate::http::handlers::record::header;
use crate::http::handlers::status::{HalfSubject, StatusChange, changed, status_states};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::preferences::Locale;
use crate::views::compositions::Row;
use crate::views::edited::EditedComposition;
use crate::views::form::Form;
use crate::views::lifecycle::States;
use crate::views::part::Part;
use crate::views::refused_part::nearest;
use crate::views::status::Status;
use crate::views::user::{Signed, User};

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/contributions/new", new);
    route.post("/patients/{ehr_id}/contributions", commit);
}

/// The compositions the page offers a new version of, newest first.
const OFFERED: u16 = 50;

/// The kind of a change that stages a new composition.
const CREATION: &str = "creation";

/// The most changes one contribution stages.
const MOST: usize = 20;

/// The change types of a contribution, the first the form's own (openEHR
/// terminology, group "audit change type").
const CONTRIBUTION_TYPES: [AuditChangeType; 3] = [
    AuditChangeType::Creation,
    AuditChangeType::Amendment,
    AuditChangeType::Modification,
];

/// What the form that opens stages; at most one is read, in this order.
#[derive(Debug, Deserialize)]
pub struct DraftQuery {
    /// The template of a new composition.
    template: Option<String>,
    /// The version of a composition a new version replaces.
    version: Option<String>,
    /// Whether the change is one of the EHR status.
    #[serde(default)]
    status: bool,
}

/// The form of one change, drawn from the CDR as it stands.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Draft {
    /// A new composition of a template.
    Creation {
        /// The form the template builds.
        form: Part<Form>,
    },
    /// A new version of a composition.
    Version {
        /// The version it replaces.
        version: Part<Edited>,
        /// Its form, `None` when it names no template and read as `None` when
        /// the form does not open it.
        form: Option<Part<Option<OpenedForm>>>,
    },
    /// A new version of the EHR status.
    Status {
        /// The current status.
        status: Part<Status>,
        /// Its lifecycle state, `None` for a status that did not read.
        states: Option<Part<States>>,
    },
}

/// The form `query` asks for, `None` when it asks for none.
///
/// # Errors
/// Fails with a `404` for a `version` that is no version id.
async fn draft(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    query: DraftQuery,
    locale: Locale,
) -> laravel::Result<Option<Draft>> {
    if let Some(template) = query.template {
        let read = cdr.web_template(credential, template.trim()).await;
        return Ok(Some(Draft::Creation {
            form: Part::of("template", read, |wt| Form::blank(&wt)),
        }));
    }
    if let Some(version) = query.version {
        let uid = version_uid(&version)?;
        let version = cdr
            .composition_version(credential, ehr_id, &uid)
            .await
            .map(|held| held.original);
        let read = version.as_ref().ok();
        let template = read.and_then(template_of);
        let form = match (template, read.and_then(|version| version.data.as_ref())) {
            (Some(template), Some(composition)) => Some(Part::of(
                "template",
                cdr.web_template(credential, &template).await,
                |wt| OpenedForm::of(composition, &wt, locale),
            )),
            _ => None,
        };
        return Ok(Some(Draft::Version {
            version: Part::of("composition version", version, |version| {
                Edited::of(&uid, &version)
            }),
            form,
        }));
    }
    if query.status {
        let status = cdr.ehr_status(credential, ehr_id).await;
        let lifecycle = status_states(cdr, credential, ehr_id, status.as_ref().ok()).await;
        return Ok(Some(Draft::Status {
            status: Part::of("EHR status", status, |status| Status::from(&status)),
            states: lifecycle,
        }));
    }
    Ok(None)
}

/// `GET /patients/{ehr_id}/contributions/new`: what a change may be staged
/// of and, once one is picked, its form.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`, or for a `version`
/// that is no version id.
pub async fn new(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    locale: Locale,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<DraftQuery>,
) -> laravel::Result<Page> {
    let (newest, parameters) = Narrowing::default().page(0, OFFERED);
    let (head, templates, compositions, draft) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.templates(&credential, Adl::Adl14),
        cdr.query(&credential, Scope::Record(ehr_id), &newest, &parameters),
        draft(&cdr, &credential, ehr_id, query, locale),
    );
    let record = header(head)?;
    Ok(inertia::render(
        "Record/NewContribution",
        props! {
            ehrId => ehr_id,
            record => record,
            templates => Part::of("templates", templates, |list| {
                list.into_iter().map(|template| template.template_id).collect::<Vec<_>>()
            }),
            compositions => Part::of("compositions", compositions.and_then(Listed::of), |rows| {
                rows.into_iter().map(Row::from).collect::<Vec<_>>()
            }),
            draft => draft?,
            changeTypes => CHANGE_TYPES.map(AuditChangeType::code),
            contributionTypes => CONTRIBUTION_TYPES.map(AuditChangeType::code),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// One staged change as the page posts it: the fields its `kind` takes, the
/// others left out.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct Staged {
    /// What it stages: `creation`, `version` or `status`.
    kind: String,
    /// The template a new composition's form was built from.
    #[serde(default)]
    template: String,
    /// The start of a new composition's care event, an RFC 3339 instant.
    #[serde(default)]
    start: String,
    /// Its care setting, a code of the openEHR `setting` group.
    #[serde(default)]
    setting: String,
    /// The version a new version replaces.
    #[serde(default)]
    version: String,
    /// The change type of a composition's new version, a code of the
    /// openEHR "audit change type" group.
    #[serde(default)]
    change_type: String,
    /// The lifecycle state of a new version, a code of the openEHR "version
    /// lifecycle state" group; empty keeps the one of a status.
    #[serde(default)]
    lifecycle: String,
    /// Each input's text of a composition, by its FLAT key.
    #[serde(default)]
    values: BTreeMap<String, Option<String>>,
    /// The status's `is_queryable`.
    #[serde(default)]
    queryable: bool,
    /// The status's `is_modifiable`.
    #[serde(default)]
    modifiable: bool,
    /// The namespace of the status's subject reference.
    namespace: Option<String>,
    /// A new subject id; empty keeps the stored one.
    subject: Option<String>,
}

impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Staged")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The staged changes as the page posts them.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct ContributionInput {
    /// Why the record changes, the description of every audit.
    #[validate(
        required.message("description"),
        max_length(500).message("descriptionLength")
    )]
    description: String,
    /// The change type of the contribution, a code of the openEHR "audit
    /// change type" group.
    #[validate(required.message("changeType"))]
    change_type: String,
    /// The changes, in the order they were staged.
    changes: Vec<Staged>,
}

impl std::fmt::Debug for ContributionInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContributionInput")
            .field("change_type", &self.change_type)
            .field("changes", &self.changes)
            .finish_non_exhaustive()
    }
}

/// Why a staged change gives no version.
enum Unstaged {
    /// Fields of it are refused.
    Fields(Vec<Refused>),
    /// A read it needs failed.
    Cdr(CdrError),
}

impl From<Vec<Refused>> for Unstaged {
    fn from(refused: Vec<Refused>) -> Self {
        Self::Fields(refused)
    }
}

impl From<CdrError> for Unstaged {
    fn from(error: CdrError) -> Self {
        Self::Cdr(error)
    }
}

/// The refusal of `field` with `code`.
fn field(field: &str, code: &'static str) -> Unstaged {
    Unstaged::Fields(vec![Refused {
        field: field.to_owned(),
        code,
    }])
}

/// The commit a change is staged for: the record, who signed in and where.
struct Desk<'a> {
    cdr: &'a Cdr,
    credential: &'a Credential,
    ehr_id: Uuid,
    site: &'a Site,
    /// The composer of a new composition, `None` when nobody is known.
    composer: Option<PartyIdentifiedData>,
    now: jiff::Timestamp,
    /// The language the numbers are typed in.
    locale: Locale,
}

impl Desk<'_> {
    /// The version the staged change `staged` commits, with the keys
    /// [`Self::version`] answers.
    ///
    /// # Errors
    /// Returns [`Unstaged::Fields`] for a kind the page does not stage or a
    /// field its form refuses, and [`Unstaged::Cdr`] for a read the CDR
    /// refused or failed.
    async fn change(&self, staged: Staged) -> Result<(Change, Vec<String>), Unstaged> {
        match staged.kind.as_str() {
            CREATION => Ok((self.creation(staged).await?, Vec::new())),
            "version" => self.version(staged).await,
            "status" => Ok((self.status(staged).await?, Vec::new())),
            _ => Err(field("kind", "kind")),
        }
    }

    /// The first version of a new composition.
    async fn creation(&self, staged: Staged) -> Result<Change, Unstaged> {
        let wt = self
            .cdr
            .web_template(self.credential, staged.template.trim())
            .await?;
        let form = Form::blank(&wt);
        let event = Event {
            start: &staged.start,
            setting: &staged.setting,
        };
        let context = context(self.site, self.composer.as_ref(), &form, event);
        let document = document(&form, context, &staged.values, self.locale)?;
        let built =
            composition(&document, &wt, self.now).map_err(|_unbuilt| field("values", "refused"))?;
        Ok(Change {
            kind: AuditChangeType::Creation,
            replaces: None,
            state: VersionLifecycleState::Complete,
            data: Some(Versionable::Composition(built)),
        })
    }

    /// The version after the one a composition's form was drawn from,
    /// with the key of each stored value its template does not allow that the person
    /// left as it is.
    async fn version(&self, staged: Staged) -> Result<(Change, Vec<String>), Unstaged> {
        let uid = replaced(&staged)?;
        let kind = CHANGE_TYPES
            .into_iter()
            .find(|kind| kind.code() == staged.change_type.trim())
            .ok_or_else(|| field("changeType", "changeType"))?;
        let read = self
            .cdr
            .composition_version(self.credential, self.ehr_id, &uid)
            .await?
            .original;
        let state = next_state(state_of(&read), &staged.lifecycle)
            .ok_or_else(|| field("lifecycle", "lifecycle"))?;
        let template = template_of(&read).ok_or_else(|| field("template", "none"))?;
        let stored = read.data.ok_or_else(|| field("template", "none"))?;
        let wt = self.cdr.web_template(self.credential, &template).await?;
        let edited = EditedComposition::open(&stored, &wt, &self.now.to_string(), self.locale)
            .map_err(|_unopened| field("values", "unopened"))?;
        let edited = edited.with_draft(state == VersionLifecycleState::Incomplete);
        let next = edited
            .next_or_refusals(&staged.values, &wt)
            .map_err(|all| all.into_iter().map(Refused::from).collect::<Vec<_>>())?;
        let change = Change {
            kind,
            replaces: Some(uid),
            state,
            data: Some(Versionable::Composition(next)),
        };
        let kept = edited.unlisted(&staged.values).into_iter();
        Ok((change, kept.map(str::to_owned).collect()))
    }

    /// The version after the one the status's form was drawn from.
    async fn status(&self, staged: Staged) -> Result<Change, Unstaged> {
        let uid = replaced(&staged)?;
        let (current, state) = futures::try_join!(
            self.cdr.ehr_status(self.credential, self.ehr_id),
            self.cdr
                .ehr_status_state(self.credential, self.ehr_id, &uid),
        )?;
        let state = chosen_or_kept(state, Some(&staged.lifecycle))
            .ok_or_else(|| field("lifecycle", "lifecycle"))?;
        let change = StatusChange {
            queryable: staged.queryable,
            modifiable: staged.modifiable,
            namespace: staged.namespace,
            subject: staged.subject,
        };
        let status = changed(current, change).map_err(|HalfSubject| field("subject", "both"))?;
        Ok(Change {
            kind: AuditChangeType::Modification,
            replaces: Some(uid),
            state,
            data: Some(Versionable::EhrStatus(status)),
        })
    }
}

/// The version `staged` replaces.
fn replaced(staged: &Staged) -> Result<VersionUid, Unstaged> {
    staged
        .version
        .parse()
        .map_err(|_no_version_id| field("version", "stale"))
}

/// `POST /patients/{ehr_id}/contributions`: commits every staged change as
/// one contribution, or none of them.
///
/// # Errors
/// Fails validation with `changes` for a post of none or too many,
/// `changeType` for a change type the form does not offer, `committer` for a
/// session that names no user, `changes.{index}.{field}` for a change its
/// form refuses, `changes.{index}.values.{key}` or `changes.{index}.refused` for
/// one the CDR refuses, `version` when a version one of them replaces is no
/// longer the latest, and `cdr` for any other refusal or failure of the CDR.
pub async fn commit(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    provider: Inject<Provider>,
    (Signed(credential), Extension(held)): (Signed, Extension<Held>),
    locale: Locale,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<ContributionInput>,
) -> laravel::Result<Redirect> {
    if input.changes.is_empty() || input.changes.len() > MOST {
        invalid!(changes => "count");
    }
    let Some(kind) = CONTRIBUTION_TYPES
        .into_iter()
        .find(|kind| kind.code() == input.change_type.trim())
    else {
        invalid!(changeType => "changeType");
    };
    let Some(committer) = committer(&held, &provider) else {
        invalid!(committer => "none");
    };
    // Only a new composition names its composer; a new version keeps the one it has.
    let composes = input.changes.iter().any(|staged| staged.kind == CREATION);
    let known = if composes || committer.is_account() {
        cdr.known(&credential)
            .await
            .or_else(|error| failed(&error))?
    } else {
        None
    };
    let desk = Desk {
        cdr: &cdr,
        credential: &credential,
        ehr_id,
        site: &site,
        composer: composer(known.clone().and_then(named), User::of(&held).as_ref()),
        now: jiff::Timestamp::now(),
        locale,
    };
    let mut changes = Vec::with_capacity(input.changes.len());
    let mut kept = Vec::with_capacity(input.changes.len());
    let mut refusals = Vec::new();
    for (index, staged) in input.changes.into_iter().enumerate() {
        match desk.change(staged).await {
            Ok((change, unlisted)) => {
                changes.push(change);
                kept.push(unlisted);
            }
            Err(Unstaged::Fields(refused)) => {
                refusals.extend(refused.into_iter().map(|one| Refused {
                    field: format!("changes.{index}.{}", one.field),
                    code: one.code,
                }));
            }
            Err(Unstaged::Cdr(error)) => return failed(&error),
        }
    }
    if !refusals.is_empty() {
        return raise(refusals);
    }
    let audit = Audit {
        committer: committer.stated(known),
        kind,
        description: Some(input.description.trim().to_owned()),
    };
    let contribution = audit
        .contribution(changes)
        .or_else(|error| failed(&error))?;
    match cdr
        .commit_contribution(&credential, ehr_id, &contribution)
        .await
    {
        Ok(()) => Ok(Redirect::to(format!("/patients/{ehr_id}/contributions"))
            .with(NOTICE, "contributionCommitted")),
        Err(error) => match told(&error, &contribution, &kept) {
            Some(errors) => Err(errors.into()),
            None => failed(&error),
        },
    }
}

/// The form errors of the one version of `contribution` that `error` refuses,
/// `None` for a refusal of no one version.
///
/// They stand at each input whose stored value the template does not allow, by
/// `kept`, and at the whole change, with the names of the nodes the CDR refused:
/// it can refuse another value than a kept one.
///
/// NOTE: our own design (#8279); a contribution is committed whole (RM common, change control),
/// so the person has to know which of its versions stops the others.
fn told(
    error: &CdrError,
    contribution: &NewContribution,
    kept: &[Vec<String>],
) -> Option<InvalidInput> {
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        return None;
    }
    let (index, paths) = error.refused_member()?;
    let mut errors = InvalidInput::new();
    let kept = kept.get(index)?;
    for key in kept {
        errors.add(format!("changes.{index}.values.{key}"), "unlisted");
    }
    let data = contribution.versions.get(index)?.data.as_ref()?;
    let tree = to_canonical_value(data);
    let named = paths
        .iter()
        .map(|path| nearest(&tree, path).names.join(" › "));
    let places: BTreeSet<String> = named.filter(|place| !place.is_empty()).collect();
    if !places.is_empty() {
        let places: Vec<String> = places.into_iter().take(PLACES).collect();
        errors.add(format!("changes.{index}.refused"), places.join("; "));
    } else if kept.is_empty() {
        errors.add(format!("changes.{index}.refused"), UNPLACED);
    }
    Some(errors)
}

/// The code of a refused change whose place has no name.
const UNPLACED: &str = "unplaced";

/// The most refused places one change names.
const PLACES: usize = 5;

/// The form error of a commit the CDR refused or failed: a `412` is a newer
/// version saved since a change was staged, anything else the failure's code.
fn failed<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "commit a contribution", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}
