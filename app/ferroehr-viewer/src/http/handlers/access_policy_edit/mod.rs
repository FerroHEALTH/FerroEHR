// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy's edit, shown before it is committed.
//!
//! `GET /access-policy/edit` draws the form over the version in force,
//! `POST /access-policy/edit` the same form with what the posted members
//! change, and `PUT /access-policy` commits them as the next version.
//!
//! The form names each item it keeps by its place in the version it was
//! drawn from, so a member or an attribute the form has no field for travels
//! unchanged. The commit names that version in `If-Match`, and the CDR
//! refuses it with `412` once another write came first. No openEHR
//! specification governs the page: our own design over the draft access
//! control package.

mod next;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::draft::access_control::terminology::log::AccessorKind;
use openehr_rm::draft::access_control::terminology::{
    CallerKind, Confidentiality, DirectiveKind, OperationClass, Term, Withheld,
};
use serde::Serialize;

use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::access_policy::admitted;
use crate::http::handlers::status::version_refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::access_policy::Policy;
use crate::views::part::Part;
use crate::views::policy_changes::{Change, changes};
use crate::views::user::Signed;

/// The purposes of use the form offers, the codes of HL7 Terminology
/// `v3-ActReason` the draft package names, with their display names.
const PURPOSES: [(&str, &str); 4] = [
    ("TREAT", "treatment"),
    ("ETREAT", "emergency treatment"),
    ("CAREMGT", "care management"),
    ("BTG", "break the glass"),
];

/// The terminology id of [`PURPOSES`].
const ACT_REASON: &str = "HL7_ActReason";

/// What the log names a commit that failed.
const COMMIT: &str = "commit the access policy";

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-policy/edit", edit);
    route.post("/access-policy/edit", review);
    route.put("/access-policy", commit);
}

/// One justification as the form posts it.
#[laravel::input]
#[derive(Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JustificationInput {
    /// The place of the stored justification the row keeps, `None` for one
    /// the form adds.
    kept: Option<usize>,
    /// Whether an added justification is an emergency.
    #[serde(default)]
    emergency: bool,
    /// The [`PURPOSES`] codes of an added justification.
    #[serde(default)]
    purposes: Vec<String>,
}

/// One classification as the form posts it.
#[laravel::input]
#[derive(Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClassificationInput {
    /// The place of the stored classification the row keeps.
    kept: Option<usize>,
    /// The classification's name.
    name: Option<String>,
    /// The archetype an added classification covers.
    archetype: Option<String>,
    /// The confidentiality level code an added classification gives.
    level: Option<String>,
}

/// One rule or catalogue directive as the form posts it.
#[laravel::input]
#[derive(Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectiveInput {
    /// The place of the stored directive the row keeps.
    kept: Option<usize>,
    /// The directive's name.
    name: Option<String>,
    /// `emergency_override`.
    #[serde(default)]
    emergency: bool,
    /// The kind of an added catalogue directive.
    kind: Option<String>,
    /// The effect of an added directive, `permit` or `deny`.
    effect: Option<String>,
    /// The kind of caller an added directive applies to, empty for every one.
    caller: Option<String>,
    /// The operations an added directive covers, empty for every one.
    #[serde(default)]
    operations: Vec<String>,
    /// The archetype an added directive covers, empty for the whole EHR.
    archetype: Option<String>,
    /// The issuer of an added catalogue directive's identifier.
    issuer: Option<String>,
    /// The id of an added catalogue directive's identifier.
    identifier: Option<String>,
}

/// One restriction of the patient's view of the log as the form posts it.
#[laravel::input]
#[derive(Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictionInput {
    /// The place of the stored restriction the row keeps.
    kept: Option<usize>,
    /// The restriction's name.
    name: Option<String>,
    /// The kinds of accessor an added restriction covers.
    #[serde(default)]
    accessors: Vec<String>,
    /// The attributes an added restriction withholds.
    #[serde(default)]
    withheld: Vec<String>,
    /// The provision an added restriction rests on, in words.
    ground: Option<String>,
    /// The terminology that codes the provision.
    terminology: Option<String>,
    /// The provision's code.
    code: Option<String>,
}

/// The next version of the policy as the form posts it.
#[laravel::input]
#[derive(Debug)]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct PolicyInput {
    /// The version the form was drawn from, the one the commit replaces.
    #[validate(required.message("version"))]
    version: String,
    /// `care_relationship_required`.
    #[serde(default)]
    care_required: bool,
    /// `relationship_grace`, empty for none.
    grace: Option<String>,
    /// `self_declared_care`, empty to refuse a self-declared relationship.
    self_declared: Option<String>,
    /// `purpose_required`.
    #[serde(default)]
    purpose_required: bool,
    /// The justifications, in their order.
    #[serde(default)]
    justifications: Vec<JustificationInput>,
    /// The classifications, in their order.
    #[serde(default)]
    classifications: Vec<ClassificationInput>,
    /// The confidentiality level codes answered as absent.
    #[serde(default)]
    concealed: Vec<String>,
    /// The controller's rules, in their order.
    #[serde(default)]
    rules: Vec<DirectiveInput>,
    /// The catalogue's directives, in their order.
    #[serde(default)]
    catalogue: Vec<DirectiveInput>,
    /// The restrictions of the patient's view of the log, in their order.
    #[serde(default)]
    restrictions: Vec<RestrictionInput>,
    /// `log_retention.in_union`.
    #[serde(default)]
    in_union: bool,
    /// `log_retention.period`, empty for no end.
    log_period: Option<String>,
}

/// The codes the form offers for an added item, each from the group of the
/// draft access terminology the attribute is bound to.
#[derive(Debug, Serialize)]
struct Choices {
    /// The purposes of use of a justification.
    purposes: Vec<&'static str>,
    /// The confidentiality levels.
    levels: Vec<&'static str>,
    /// The kinds of caller.
    callers: Vec<&'static str>,
    /// The operations.
    operations: Vec<&'static str>,
    /// The kinds of a directive a subject accepts.
    kinds: Vec<&'static str>,
    /// The kinds of accessor of the access log.
    accessors: Vec<&'static str>,
    /// The attributes of an accessor the subject view may withhold.
    withheld: Vec<&'static str>,
}

/// The code of every term of the group `T`.
fn codes<T: Term>() -> Vec<&'static str> {
    T::ALL.iter().map(|term| term.code()).collect()
}

impl Choices {
    /// Every choice.
    fn all() -> Self {
        Self {
            purposes: PURPOSES.iter().map(|(code, _)| *code).collect(),
            levels: Confidentiality::ALL.map(Confidentiality::code).to_vec(),
            callers: codes::<CallerKind>(),
            operations: codes::<OperationClass>(),
            kinds: DirectiveKind::ALL
                .iter()
                .filter(|kind| acceptable(**kind))
                .map(|kind| kind.code())
                .collect(),
            accessors: codes::<AccessorKind>(),
            withheld: codes::<Withheld>(),
        }
    }
}

/// Whether a subject can accept a directive of `kind` from the catalogue: a
/// controller rule and an exclusion are the controller's own
/// (`Catalogue_not_controller_rules`).
fn acceptable(kind: DirectiveKind) -> bool {
    !matches!(
        kind,
        DirectiveKind::ControllerRule | DirectiveKind::Exclusion
    )
}

/// The form over the policy in `history`, with what the posted members
/// change once they are reviewed.
fn form(
    history: Result<super::access_policy::History, CdrError>,
    review: Option<Vec<Change>>,
) -> Page {
    inertia::render(
        "Access/PolicyEdit",
        props! {
            policy => Part::of("access policy", history, |history| {
                history.first().and_then(Policy::of)
            }),
            review => review,
            choices => Choices::all(),
        },
    )
}

/// `GET /access-policy/edit`: the form over the policy in force.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the policy.
pub async fn edit(cdr: Inject<Cdr>, Signed(credential): Signed) -> laravel::Result<Page> {
    let history = admitted(cdr.access_policy_history(&credential).await)?;
    Ok(form(history, None))
}

/// `POST /access-policy/edit`: the form with what the posted members change
/// of the version in force; nothing is committed.
///
/// # Errors
/// Fails validation as [`next`] does.
pub async fn review(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<PolicyInput>,
) -> laravel::Result<Page> {
    let next = next(&cdr, &credential, &input).await?;
    Ok(form(Ok(next.history), Some(next.changes)))
}

/// `PUT /access-policy`: commits the posted members as the next version.
///
/// # Errors
/// Fails validation as [`next`] does, with `version` when another version
/// was committed since the form was drawn, and with `cdr` for any other
/// refusal or failure of the CDR.
pub async fn commit(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<PolicyInput>,
) -> laravel::Result<Redirect> {
    let next = next(&cdr, &credential, &input).await?;
    if next.changes.is_empty() {
        invalid!(changes => "none");
    }
    match cdr
        .commit_access_policy(&credential, &input.version, &next.policy)
        .await
    {
        Ok(()) => Ok(Redirect::to("/access-policy").with(NOTICE, "policyCommitted")),
        Err(error) => version_refused(&error, COMMIT),
    }
}

/// What a posted form makes of the policy it was drawn from.
struct Next {
    /// Every version the CDR holds, newest first.
    history: super::access_policy::History,
    /// The next version of the policy.
    policy: AccessPolicy,
    /// What it changes.
    changes: Vec<Change>,
}

/// The policy `input` makes of the version it was drawn from.
///
/// # Errors
/// Fails validation with `version` when that version is no longer the
/// newest, with `cdr` when the CDR does not answer the policy, and as
/// [`next::edited`] does.
async fn next(cdr: &Cdr, credential: &Credential, input: &PolicyInput) -> laravel::Result<Next> {
    let history = match cdr.access_policy_history(credential).await {
        Ok(history) => history,
        Err(error) => return version_refused(&error, COMMIT),
    };
    let Some(current) = history
        .first()
        .filter(|newest| newest.uid.value() == input.version)
        .and_then(|newest| newest.data.as_ref())
    else {
        invalid!(version => "stale");
    };
    let policy = next::edited(current, input)?;
    let changes = changes(current, &policy);
    Ok(Next {
        history,
        policy,
        changes,
    })
}
