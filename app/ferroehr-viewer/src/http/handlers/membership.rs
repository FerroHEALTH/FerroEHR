// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A professional's membership of a care team or unit.
//!
//! `POST /parties/{uid}/memberships` adds one from the page of either end,
//! `GET /memberships/{uid}` shows it with its versions, `PUT` there changes
//! its role or period and `POST /memberships/{uid}/end` ends it. The CDR
//! decides who may write one, and commits each version with the signed-in
//! user as its committer. No name reaches a log line.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Path;
use http::StatusCode;
use jiff::civil::Date;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::care_edit::{Written, edited, ended};
use crate::cdr::care_write::CareRole;
use crate::cdr::membership::{NewMembership, membership_uid, provisioned, with_role};
use crate::cdr::parties::{PartyKind, parts};
use crate::cdr::party_write::Referred;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::care_one::{cdr_day, version_of};
use crate::http::handlers::party::read;
use crate::http::handlers::status::version_refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::composition::revisions;
use crate::views::membership::{Detail, ends};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/parties/{uid}/memberships", store);
    route.get("/memberships/{uid}", show);
    route.put("/memberships/{uid}", update);
    route.post("/memberships/{uid}/end", end);
}

/// The role a form names, `None` when it names none whole.
fn role_of(
    text: Option<String>,
    code: Option<String>,
    terminology: Option<String>,
) -> Option<CareRole> {
    Some(CareRole {
        text: text?,
        code: code?,
        terminology: terminology?,
    })
}

/// A membership as the dialog posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct MembershipInput {
    /// The versioned-object id of the other end: the team of a person's
    /// page, or the person of a team's.
    #[validate(required.message("other"))]
    other: String,
    /// The role's code, empty for none.
    role: Option<String>,
    /// The role's text.
    role_text: Option<String>,
    /// The terminology of the role's code.
    role_terminology: Option<String>,
    /// The first day.
    #[validate(required.message("from"))]
    from: Date,
    /// The last day, open when empty.
    until: Option<Date>,
}

impl std::fmt::Debug for MembershipInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MembershipInput")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// `POST /parties/{uid}/memberships`: adds a membership between the party
/// the page shows and the other one, the person of the two its member.
///
/// # Errors
/// Fails validation with `other` when the two are no person and a team or
/// unit, with `until` for a last day before the first, and with `cdr` for a
/// refusal or failure of the CDR.
pub async fn store(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<MembershipInput>,
) -> laravel::Result<Redirect> {
    let Ok(other) = Uuid::parse_str(&input.other) else {
        invalid!(other => "other");
    };
    if input.until.is_some_and(|until| until < input.from) {
        invalid!(until => "until");
    }
    let (shown, chosen) =
        futures::future::join(read(&cdr, &credential, uid), read(&cdr, &credential, other)).await;
    let (shown, chosen) = match (shown, chosen) {
        (Ok(shown), Ok(chosen)) => (parts(&shown).class, parts(&chosen).class),
        (Err(failure), _) | (_, Err(failure)) => invalid!(cdr => failure.to_string()),
    };
    let (member, team, kind) = match (shown, chosen) {
        (PartyKind::Person, kind @ (PartyKind::Group | PartyKind::Organisation)) => {
            (uid, other, kind)
        }
        (kind @ (PartyKind::Group | PartyKind::Organisation), PartyKind::Person) => {
            (other, uid, kind)
        }
        _ => invalid!(other => "other"),
    };
    let membership = NewMembership {
        member,
        team: Referred {
            uid: HierObjectId::from(team),
            kind,
        },
        role: role_of(input.role_text, input.role, input.role_terminology),
        from: input.from,
        until: input.until,
    };
    match cdr.add_membership(&credential, &membership).await {
        Ok(()) => {
            Ok(Redirect::to(format!("/parties/{uid}/relationships"))
                .with(NOTICE, "membershipAdded"))
        }
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "add a membership", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}

/// The membership `uid`, `None` when the CDR holds none, or a relationship
/// that is no person's membership.
async fn find(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
) -> Result<Option<PartyRelationship>, CdrError> {
    match cdr.relationship_history(credential, uid).await {
        Ok(history) => current(cdr, credential, &history).await,
        Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The membership with the versions `history`, `None` for a deleted one and
/// for a relationship that is no person's membership.
async fn current(
    cdr: &Cdr,
    credential: &Credential,
    history: &RevisionHistory,
) -> Result<Option<PartyRelationship>, CdrError> {
    let held = cdr.current_relationship(credential, history).await?;
    Ok(held.filter(|relationship| membership_uid(relationship).is_some()))
}

/// The names of both ends of `relationship`; an end the CDR does not name
/// is drawn without its name.
async fn names(
    cdr: &Cdr,
    credential: &Credential,
    relationship: &PartyRelationship,
) -> BTreeMap<String, String> {
    let both = BTreeSet::from(ends(relationship));
    match cdr.party_names(credential, &both).await {
        Ok(names) => names,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "party names", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            BTreeMap::new()
        }
    }
}

/// `GET /memberships/{uid}`: the membership with its versions.
///
/// # Errors
/// Fails with a `404` when the CDR holds no membership of that id.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
) -> laravel::Result<Page> {
    let history = cdr.relationship_history(&credential, uid).await;
    let membership = match &history {
        Ok(history) => match current(&cdr, &credential, history).await {
            Ok(None) => laravel::abort!(404),
            Ok(Some(relationship)) => {
                let names = names(&cdr, &credential, &relationship).await;
                Part::Read {
                    value: Detail::of(&relationship, &names, cdr_day()),
                }
            }
            Err(error) => Part::of("a membership", Err(error), |detail: Detail| detail),
        },
        Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => laravel::abort!(404),
        // The part of the versions below logs this one failure.
        Err(error) => Part::Failed {
            failure: error.failure(),
        },
    };
    Ok(inertia::render(
        "Membership",
        props! {
            uid => uid,
            membership => membership,
            revisions => Part::of("membership history", history, |history| revisions(&history)),
        },
    ))
}

/// The membership a write starts from.
///
/// # Errors
/// Fails with a `404` when the CDR holds no membership of that id, and fails
/// validation with `owner` for one an identity provider keeps and with `cdr`
/// when the CDR refuses or fails the read.
async fn stored(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
    write: &'static str,
) -> laravel::Result<PartyRelationship> {
    match find(cdr, credential, uid).await {
        Ok(Some(relationship)) if provisioned(&relationship) => invalid!(owner => "provisioned"),
        Ok(Some(relationship)) => Ok(relationship),
        Ok(None) => laravel::abort!(404),
        Err(error) => version_refused(&error, write),
    }
}

/// A changed membership as the sheet posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct ChangeInput {
    /// The version the sheet was drawn from, the one the commit replaces.
    #[validate(required.message("version"))]
    version: String,
    /// The role's code, empty for none.
    role: Option<String>,
    /// The role's text.
    role_text: Option<String>,
    /// The terminology of the role's code.
    role_terminology: Option<String>,
    /// The first day, open when empty.
    from: Option<Date>,
    /// The last day, open when empty.
    until: Option<Date>,
}

impl std::fmt::Debug for ChangeInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangeInput")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// The version an end replaces.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct EndInput {
    /// The version the page was drawn from.
    #[validate(required.message("version"))]
    version: String,
}

/// `PUT /memberships/{uid}`: commits the posted role and period as the
/// version after the one the sheet was drawn from; a part that is as stored
/// goes back as stored.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `until` for a
/// last day before the first, `owner` for a membership an identity provider
/// keeps, `version` when a newer version was saved meanwhile, `lifecycle` for
/// one that is inactive or abandoned, and `cdr` for any other refusal or
/// failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<ChangeInput>,
) -> laravel::Result<Redirect> {
    const WRITE: &str = "change a membership";
    if let (Some(from), Some(until)) = (input.from, input.until)
        && until < from
    {
        invalid!(until => "until");
    }
    let held = stored(&cdr, &credential, uid, WRITE).await?;
    let role = role_of(input.role_text, input.role, input.role_terminology);
    let written = Written {
        role: None,
        from: input.from,
        until: input.until,
    };
    let Ok(relationship) = edited(with_role(held, role.as_ref()), &written) else {
        invalid!(cdr => "unreadable");
    };
    save(
        &cdr,
        &credential,
        uid,
        (&input.version, &relationship),
        WRITE,
    )
    .await?;
    Ok(Redirect::to(format!("/memberships/{uid}")).with(NOTICE, "membershipChanged"))
}

/// `POST /memberships/{uid}/end`: commits a version that ends the membership
/// today.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `end` for one
/// that has not begun, and otherwise as [`update`].
pub async fn end(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<EndInput>,
) -> laravel::Result<Redirect> {
    const WRITE: &str = "end a membership";
    let Ok(relationship) = ended(stored(&cdr, &credential, uid, WRITE).await?, cdr_day()) else {
        invalid!(end => "notBegun");
    };
    save(
        &cdr,
        &credential,
        uid,
        (&input.version, &relationship),
        WRITE,
    )
    .await?;
    Ok(Redirect::to(format!("/memberships/{uid}")).with(NOTICE, "membershipEnded"))
}

/// Commits `relationship` as the version of the membership `uid` after
/// `replaces`, `write` naming it in the log.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved meanwhile,
/// with `lifecycle` for a version that is inactive or abandoned, and with
/// `cdr` for any other refusal or failure of the CDR.
async fn save(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
    (replaces, relationship): (&str, &PartyRelationship),
    write: &'static str,
) -> laravel::Result<()> {
    let version = version_of(replaces, uid)?;
    let state = match cdr.kept_state(credential, &version).await {
        Ok(Some(state)) => state,
        Ok(None) => invalid!(lifecycle => "lifecycle"),
        Err(error) => return version_refused(&error, write),
    };
    match cdr
        .change_relationship(credential, &version, relationship, state)
        .await
    {
        Ok(()) => Ok(()),
        Err(error) => version_refused(&error, write),
    }
}
