// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party form: `GET /parties/new` and `POST /parties/new` add a party,
//! `GET /parties/{uid}/edit` and `PUT /parties/{uid}` save its next version.
//!
//! The path holds the party's versioned-object id, an id the CDR mints; the
//! identifier the form posts travels only in the body. A refusal comes back
//! to the form as the `cdr` error, a version that is no longer the latest as
//! the `version` error. No identifier reaches a log line.

use std::collections::{BTreeMap, BTreeSet};

use axum::Extension;
use axum::extract::Path;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::json::to_canonical_value;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::chosen_or_kept;
use crate::cdr::parties::{PartyKind, parts};
use crate::cdr::party_edit::edited;
use crate::cdr::party_write::{Field, PartOf, Referred, Unwritable, Written, new_party};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::lost_answer::{Attempt, InState, Writer, committer};
use crate::http::handlers::party::read;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::lifecycle::States;
use crate::views::part::Part;
use crate::views::party_form::{Draft, PartyForm};
use crate::views::party_refused::{refused_parts, repaired, told_faults};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties/new", new);
    route.post("/parties/new", create);
    route.get("/parties/{uid}/edit", edit);
    route.put("/parties/{uid}", update);
}

/// What the form posts for a party that is part of none.
///
/// It is a choice of its own, so an answer that names nothing never removes
/// the stored one.
const NOBODY: &str = "none";

/// A party as the form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct PartyInput {
    /// Its kind, which a new party names and an edit keeps.
    kind: Option<String>,
    /// Its name.
    #[validate(required.message("name"), max_length(200).message("nameLength"))]
    name: String,
    /// Its type.
    kind_text: Option<String>,
    /// Who issued its identifier.
    issuer: Option<String>,
    /// Its identifier; empty keeps a person's stored one.
    identifier: Option<String>,
    /// Its address.
    address: Option<String>,
    /// The party it is part of, or for a role the actor that performs it;
    /// `none` for none, and empty for the one the party has.
    part_of: Option<String>,
    /// That party's kind.
    part_of_kind: Option<String>,
    /// The version the form was drawn from, the one an edit replaces.
    version: Option<String>,
    /// The lifecycle state of the new version, a code of the openEHR
    /// "version lifecycle state" group; empty keeps the one it has.
    lifecycle: Option<String>,
    /// The code chosen for a stored value its template does not allow, by the
    /// key of its part ([`crate::views::party_refused::RefusedPart`]).
    #[serde(default)]
    replaced: BTreeMap<String, String>,
    /// The keys of the parts to leave out.
    #[serde(default)]
    cleared: Vec<String>,
}

impl std::fmt::Debug for PartyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartyInput")
            .field("kind", &self.kind)
            .field("identifier", &self.identifier.is_some())
            .finish_non_exhaustive()
    }
}

/// `text` trimmed, `None` when nothing is left.
fn given(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

impl PartyInput {
    /// The parts the form posted, for a party that is part of `held`.
    ///
    /// # Errors
    /// Fails validation with `partOf` for a party named without its kind.
    fn written(self, held: Option<&str>) -> laravel::Result<Written> {
        let part_of = match given(self.part_of) {
            None => PartOf::Kept,
            Some(uid) if uid == NOBODY => PartOf::Nobody,
            Some(uid) if Some(uid.as_str()) == held => PartOf::Kept,
            Some(uid) => {
                let kind = self.part_of_kind.as_deref().and_then(PartyKind::of_class);
                let (Ok(uid), Some(kind)) = (Uuid::parse_str(&uid), kind) else {
                    invalid!(partOf => "partOf");
                };
                PartOf::Named(Referred {
                    uid: HierObjectId::from(uid),
                    kind,
                })
            }
        };
        Ok(Written {
            name: self.name.trim().to_owned(),
            kind_text: given(self.kind_text),
            issuer: given(self.issuer),
            identifier: given(self.identifier),
            address: given(self.address),
            part_of,
        })
    }
}

/// `GET /parties/new`: the form of a new party.
pub async fn new() -> Page {
    let form = PartyForm {
        uid: None,
        draft: None,
        states: None,
    };
    inertia::render("PartyForm", props! { form => form })
}

/// `draft` with the name of the party it is part of. A name the CDR does not
/// answer leaves the form without it.
async fn named(cdr: &Cdr, credential: &Credential, mut draft: Draft) -> Draft {
    let ids: BTreeSet<String> = draft.part_of.iter().cloned().collect();
    match cdr.party_names(credential, &ids).await {
        Ok(mut names) => {
            draft.part_of_name = draft.part_of.as_ref().and_then(|uid| names.remove(uid));
        }
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "part of", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
        }
    }
    draft
}

/// The template `party` names, `None` for a party that names none and for a
/// template the CDR does not answer. The form then offers nothing for a refused
/// value, and a refused save still names it.
async fn template_of(cdr: &Cdr, credential: &Credential, party: &Party) -> Option<WebTemplate> {
    let tree = to_canonical_value(party);
    let id = tree
        .pointer("/archetype_details/template_id/value")?
        .as_str()?;
    match cdr.web_template_of_either(credential, id).await {
        Ok(template) => Some(template),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "party template", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            None
        }
    }
}

/// What the form shows of `party`: its fields, the name of the party it is
/// part of, and the values its template does not allow.
async fn drawn(cdr: &Cdr, credential: &Credential, party: &Party) -> Draft {
    let (mut draft, template) = futures::join!(
        named(cdr, credential, Draft::of(party)),
        template_of(cdr, credential, party),
    );
    draft.refused = template.map_or_else(Vec::new, |template| refused_parts(party, &template));
    draft
}

/// `stored` with the changes `input` asks of its refused parts, each named by
/// its place in that version, the one the form was drawn from.
///
/// # Errors
/// Fails validation with `refused.{key}` for a part or a value the template
/// does not allow a change of.
async fn repair(
    cdr: &Cdr,
    credential: &Credential,
    stored: Party,
    input: &PartyInput,
) -> laravel::Result<Party> {
    if input.replaced.is_empty() && input.cleared.is_empty() {
        return Ok(stored);
    }
    let Some(template) = template_of(cdr, credential, &stored).await else {
        invalid!(cdr => "unreadable");
    };
    match repaired(&stored, &template, &input.replaced, &input.cleared) {
        Ok(party) => Ok(party),
        Err(key) => invalid!(format!("refused.{key}") => "refused"),
    }
}

/// `GET /parties/{uid}/edit`: the form of the party's next version.
pub async fn edit(cdr: Inject<Cdr>, Signed(credential): Signed, Path(uid): Path<Uuid>) -> Page {
    let draft = match read(&cdr, &credential, uid).await {
        Ok(party) => Part::Read {
            value: drawn(&cdr, &credential, &party).await,
        },
        Err(failure) => Part::Failed { failure },
    };
    let version = match &draft {
        Part::Read { value } => value.version.parse::<VersionUid>().ok(),
        Part::Failed { .. } => None,
    };
    let states = match &version {
        Some(version) => Some(Part::of(
            "party version",
            cdr.party_state(&credential, version).await,
            States::from,
        )),
        None => None,
    };
    let form = PartyForm {
        uid: Some(uid.to_string()),
        draft: Some(draft),
        states,
    };
    inertia::render("PartyForm", props! { form => form })
}

/// `POST /parties/new`: creates the party, then writes "part of" into it,
/// and opens its page.
///
/// # Errors
/// Fails validation with `kind` for a party of no kind, with `partOf` for a
/// role that names no actor, and with `cdr` for a refusal or failure of the
/// CDR.
pub async fn create(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Valid(input): Valid<PartyInput>,
) -> laravel::Result<Redirect> {
    let Some(kind) = input.kind.as_deref().and_then(PartyKind::of_class) else {
        invalid!(kind => "kind");
    };
    let written = input.written(None)?;
    let party = match new_party(kind, &written) {
        Ok(party) => party,
        Err(error) => return unwritable(error),
    };
    let created = match cdr.create_party(&credential, kind, &party).await {
        Ok(created) => created,
        Err(error) => return refused_party(&error, &party, "create a party"),
    };
    let version = parts(&created)
        .uid
        .map(|uid| uid.value().parse::<VersionUid>());
    let Some(Ok(version)) = version else {
        return refused(&CdrError::Shape, "create a party");
    };
    let uid = version.object();
    if kind != PartyKind::Role && matches!(written.part_of, PartOf::Named(_)) {
        let source = Referred {
            uid: HierObjectId::from(uid),
            kind,
        };
        let related = match edited(created, &source, &written) {
            Ok(related) => related,
            Err(error) => return unwritable(error),
        };
        let attempt = Attempt {
            by: committer(&held, &provider),
            replaces: &version.to_string(),
            change: AuditChangeType::Modification,
            reason: None,
        };
        let sent = InState::sent(&related, VersionLifecycleState::Complete);
        if let Err(error) = replace(&cdr, &credential, (kind, &version), &attempt, &sent).await {
            let failure = error.failure();
            tracing::warn!(write = "add a party's part of", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            return Ok(Redirect::to(format!("/parties/{uid}/edit")).with(NOTICE, "partOfRefused"));
        }
    }
    Ok(Redirect::to(format!("/parties/{uid}")).with(NOTICE, "partyCreated"))
}

/// `PUT /parties/{uid}`: saves the posted parts as the version after the
/// one the form was drawn from, keeping every part it does not hold.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved since the
/// form was drawn, with `lifecycle` for a state the new version cannot have,
/// with `partOf` for a role that names no actor, with `refused.{key}` for a change of a
/// refused part its template does not allow, with each field that shows a node the CDR
/// refuses, and with `cdr` for any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<PartyInput>,
) -> laravel::Result<Redirect> {
    let version = given(input.version.clone()).and_then(|uid| uid.parse::<VersionUid>().ok());
    let Some(version) = version.filter(|version| version.object() == uid) else {
        invalid!(version => "version");
    };
    let shown = match cdr.party_version(&credential, &version).await {
        Ok(shown) => shown,
        Err(error) => return refused(&error, "save a party"),
    };
    let Some(state) = chosen_or_kept(shown.state, input.lifecycle.as_deref()) else {
        invalid!(lifecycle => "lifecycle");
    };
    let Some(shown) = shown.content else {
        invalid!(version => "stale");
    };
    let shown = repair(&cdr, &credential, shown, &input).await?;
    let written = input.written(Draft::of(&shown).part_of.as_deref())?;
    let kind = parts(&shown).class;
    let source = Referred {
        uid: HierObjectId::from(uid),
        kind,
    };
    let party = match edited(shown, &source, &written) {
        Ok(party) => party,
        Err(error) => return unwritable(error),
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &version.to_string(),
        change: AuditChangeType::Modification,
        reason: None,
    };
    let sent = InState::sent(&party, state);
    match replace(&cdr, &credential, (kind, &version), &attempt, &sent).await {
        Ok(()) => Ok(Redirect::to(format!("/parties/{uid}")).with(NOTICE, "partySaved")),
        Err(error) => refused_party(&error, sent.content(), "save a party"),
    }
}

/// Commits `sent` as the version of its party after the version `replaces`,
/// the one `attempt` names.
///
/// # Errors
/// Returns the errors of [`Cdr::update_party`], but for a refusal of a write
/// the CDR holds already.
async fn replace(
    cdr: &Cdr,
    credential: &Credential,
    (kind, replaces): (PartyKind, &VersionUid),
    attempt: &Attempt<'_>,
    sent: &InState<Party>,
) -> Result<(), CdrError> {
    let uid = replaces.object();
    let answer = cdr
        .update_party(credential, kind, replaces, sent.content(), sent.state())
        .await;
    if let Err(error) = answer
        && attempt
            .landed(
                &error,
                sent,
                cdr.party_history(credential, uid),
                |version| async move {
                    let version: VersionUid =
                        version.parse().map_err(|_no_version_id| CdrError::Shape)?;
                    InState::held(cdr.party_version(credential, &version).await?)
                },
            )
            .await
            .is_none()
    {
        return Err(error);
    }
    Ok(())
}

/// The form error for parts the form cannot write.
fn unwritable<T>(error: Unwritable) -> laravel::Result<T> {
    match error {
        Unwritable::NoPerformer => invalid!(partOf => "performer"),
        Unwritable::Fixed(Field::Name) => invalid!(name => "fixed"),
        Unwritable::Fixed(Field::KindText) => invalid!(kindText => "fixed"),
        Unwritable::Fixed(Field::Identifier) => invalid!(identifier => "fixed"),
        Unwritable::Fixed(Field::Address) => invalid!(address => "fixed"),
    }
}

/// The form errors for `party`, which the CDR refused: with the nodes it
/// refused the content of, each at the field that shows it and all of them
/// under `places`, one a line, and else those of [`refused`].
///
/// # Errors
/// Fails validation, always.
fn refused_party<T>(error: &CdrError, party: &Party, write: &'static str) -> laravel::Result<T> {
    let faults = error.faults();
    if faults.is_empty() {
        return refused(error, write);
    }
    let failure = error.failure();
    tracing::warn!(write, status = ?failure.status, faults = faults.len(), "the CDR refused the content of a party");
    let told = told_faults(party, &faults);
    let mut errors = InvalidInput::new().with("cdr", failure.to_string());
    for field in told.fields {
        errors.add(field, "refused");
    }
    if !told.places.is_empty() {
        errors.add("places", told.places.join("\n"));
    }
    Err(errors.into())
}

/// The form error for a write the CDR refused: a `412` is a newer version
/// saved since the form was drawn, anything else the failure's code.
fn refused<T>(error: &CdrError, write: &'static str) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}
