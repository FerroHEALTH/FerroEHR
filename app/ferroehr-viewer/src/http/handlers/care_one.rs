// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One care relationship of a record: its page, its change, its end and its
//! removal.
//!
//! `GET /patients/{ehr_id}/care/{uid}` draws it with its versions, `PUT`
//! there commits a new role or period, `POST .../end` ends it today and
//! `DELETE` removes one written in error.
//!
//! The path holds the EHR id and the relationship's id, which the CDR
//! minted. The relationship is read from the list of the record's own
//! subject, so one of another subject is a `404` here. Every write names the
//! version its page was drawn from. No carer name reaches a log line.

use axum::Extension;
use axum::extract::Path;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};
use uuid::Uuid;

use crate::cdr::care::{Care, subject_of};
use crate::cdr::care_edit::{Unwritable, Written, edited, ended};
use crate::cdr::care_write::CareRole;
use crate::cdr::composition::VersionUid;
use crate::cdr::contribute::{Change, Committer};
use crate::cdr::lifecycle::chosen_or_kept;
use crate::cdr::parties::object_id;
use crate::cdr::party_name::party_name;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::care::{author, judged, period_accepted};
use crate::http::handlers::lost_answer::{Attempt, InState, Writer};
use crate::http::handlers::record::header_beside;
use crate::http::handlers::status::version_refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::care::Detail;
use crate::views::composition::revisions;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The change of a relationship, as the log names it.
const CHANGE: &str = "change a care relationship";

/// The end of a relationship, as the log names it.
const END: &str = "end a care relationship";

/// The removal of a relationship, as the log names it.
const REMOVE: &str = "remove a care relationship";

/// The routes of this module's page, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/care/{uid}", show);
    route.put("/patients/{ehr_id}/care/{uid}", update);
    route.post("/patients/{ehr_id}/care/{uid}/end", end);
    route.delete("/patients/{ehr_id}/care/{uid}", remove);
}

/// Today in UTC, the day the CDR judges a care relationship on.
pub(crate) fn cdr_day() -> Date {
    laravel::now()
        .timestamp()
        .to_zoned_datetime(TimeZone::UTC)
        .date()
}

/// The relationship `uid` of the subject of the record `ehr_id`, `None` when
/// the CDR lists none of that id for the subject.
async fn find(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    uid: Uuid,
) -> Result<Option<Care>, CdrError> {
    let Some(subject) = subject_of(&cdr.ehr_status(credential, ehr_id).await?) else {
        return Ok(None);
    };
    let id = uid.to_string();
    Ok(cdr
        .care_relationships(credential, &subject)
        .await?
        .into_iter()
        .find(|care| {
            care.relationship
                .uid
                .as_ref()
                .is_some_and(|uid| object_id(uid.value()) == id)
        }))
}

/// `GET /patients/{ehr_id}/care/{uid}`: the relationship and its versions,
/// newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`, or lists no
/// relationship `uid` for its subject.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, Uuid)>,
) -> laravel::Result<Page> {
    let (head, found, history) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        find(&cdr, &credential, ehr_id, uid),
        cdr.relationship_history(&credential, uid),
    );
    let record = header_beside(head, false)?;
    let mut unsure = false;
    let relationship = match found {
        Ok(None) => laravel::abort!(404),
        Ok(Some(care)) => {
            let (read, judged) = futures::join!(
                cdr.carer(&credential, &care.relationship.target),
                judged(&cdr, &credential, std::slice::from_ref(&care), cdr_day()),
            );
            unsure = judged.unsure(&care);
            let carer = Part::of("a carer", read, |party| party_name(&party));
            Ok(Detail::of(&care, carer, &judged))
        }
        Err(error) => Err(error),
    };
    Ok(inertia::render(
        "Record/CareRelationship",
        props! {
            ehrId => ehr_id,
            uid => uid,
            record => record,
            relationship => Part::of("a care relationship", relationship, |detail| detail),
            unsure => unsure,
            revisions => Part::of("care relationship history", history, |history| revisions(&history)),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// A changed relationship as the sheet posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct ChangeInput {
    /// The version the sheet was drawn from, the one the commit replaces.
    #[validate(required.message("version"))]
    version: String,
    /// The care role's code, empty for a stored role that has none.
    role: Option<String>,
    /// The care role's text.
    role_text: Option<String>,
    /// The terminology of the care role's code.
    role_terminology: Option<String>,
    /// The first day, open when empty.
    from: Sometimes<Option<Date>>,
    /// The last day, open when empty.
    until: Sometimes<Option<Date>>,
}

impl std::fmt::Debug for ChangeInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangeInput")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl ChangeInput {
    /// The care role the sheet names, `None` when it names none whole.
    fn role(&self) -> Option<CareRole> {
        Some(CareRole {
            text: self.role_text.clone()?,
            code: self.role.clone()?,
            terminology: self.role_terminology.clone()?,
        })
    }
}

/// Commits `sent` as the version of its relationship after `replaces`, the
/// one `attempt` names.
///
/// # Errors
/// Returns the errors of [`Cdr::commit_care`], but for a refusal of a write
/// the CDR holds already.
async fn replace(
    cdr: &Cdr,
    credential: &Credential,
    (by, replaces): (&Committer, &VersionUid),
    attempt: &Attempt<'_>,
    sent: &InState<PartyRelationship>,
) -> Result<(), CdrError> {
    let next = Change {
        kind: attempt.change,
        replaces: Some(replaces.clone()),
        state: sent.state(),
        data: Some(sent.content().clone()),
    };
    let answer = cdr.commit_care(credential, by, next).await;
    if let Err(error) = answer
        && attempt
            .landed(
                &error,
                sent,
                cdr.relationship_history(credential, replaces.object()),
                |version| async move {
                    let version: VersionUid =
                        version.parse().map_err(|_no_version_id| CdrError::Shape)?;
                    let held = cdr.relationship_version(credential, &version).await?;
                    InState::held(held)
                },
            )
            .await
            .is_none()
    {
        return Err(error);
    }
    Ok(())
}

/// The version an end or a removal replaces.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct VersionInput {
    /// The version the page was drawn from.
    #[validate(required.message("version"))]
    version: String,
}

/// The version `text` a page was drawn from, one of the relationship `uid`.
///
/// # Errors
/// Fails validation with `version` for any other text.
pub(crate) fn version_of(text: &str, uid: Uuid) -> laravel::Result<VersionUid> {
    match text.parse::<VersionUid>() {
        Ok(version) if version.object() == uid => Ok(version),
        _ => invalid!(version => "stale"),
    }
}

/// What the version `replaces` holds, the one a write starts from, and the
/// state the next one keeps.
///
/// # Errors
/// Fails with a `404` when the subject has no such relationship, fails
/// validation with `lifecycle` for a version that is out of use, with
/// `version` for one that holds nothing, and with `cdr` when the CDR refuses
/// or fails a read.
async fn shown(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    replaces: &VersionUid,
    write: &'static str,
) -> laravel::Result<(PartyRelationship, VersionLifecycleState)> {
    let (listed, version) = futures::join!(
        find(cdr, credential, ehr_id, replaces.object()),
        cdr.relationship_version::<PartyRelationship>(credential, replaces),
    );
    match listed {
        Ok(Some(_)) => {}
        Ok(None) => laravel::abort!(404),
        Err(error) => return version_refused(&error, write),
    }
    let version = match version {
        Ok(version) => version,
        Err(error) => return version_refused(&error, write),
    };
    let Some(state) = chosen_or_kept(version.state, None) else {
        invalid!(lifecycle => "lifecycle");
    };
    let Some(relationship) = version.content else {
        invalid!(version => "stale");
    };
    Ok((relationship, state))
}

/// `PUT /patients/{ehr_id}/care/{uid}`: commits the posted role and period
/// as the version after the one the sheet was drawn from; a part that is as
/// stored goes back as stored.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `until` for a
/// last day before the first or a period the access policy refuses, `role` for a relationship that holds no role
/// to replace, `version` when a newer version was saved meanwhile, `lifecycle` for
/// one that is inactive or abandoned, and `cdr` for any other refusal or
/// failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(at): Path<(Uuid, Uuid)>,
    Valid(input): Valid<ChangeInput>,
) -> laravel::Result<Redirect> {
    let Sometimes::Present(from) = input.from else {
        invalid!(from => "missing");
    };
    let Sometimes::Present(until) = input.until else {
        invalid!(until => "missing");
    };
    if let (Some(from), Some(until)) = (from, until)
        && until < from
    {
        invalid!(until => "until");
    }
    let written = Written {
        role: input.role(),
        from,
        until,
    };
    let by = author(&held, &provider)?;
    let version = version_of(&input.version, at.1)?;
    let (shown, state) = shown(&cdr, &credential, at.0, &version, CHANGE).await?;
    let Ok(relationship) = edited(shown, &written) else {
        invalid!(role => "roleMissing");
    };
    let attempt = Attempt {
        by: Some(by.clone()),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: None,
    };
    let sent = InState::sent(&relationship, state);
    let saved = replace(&cdr, &credential, (&by, &version), &attempt, &sent).await;
    match saved {
        Ok(()) => Ok(back(at, "careChanged")),
        Err(error) => {
            period_accepted(&error, until)?;
            version_refused(&error, CHANGE)
        }
    }
}

/// `POST /patients/{ehr_id}/care/{uid}/end`: commits a version that ends the
/// relationship today.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `end` for one
/// that has not begun, `version` when a newer version was saved meanwhile,
/// `lifecycle` for one that is inactive or abandoned, and `cdr` for any other
/// refusal or failure of the CDR.
pub async fn end(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(at): Path<(Uuid, Uuid)>,
    Valid(input): Valid<VersionInput>,
) -> laravel::Result<Redirect> {
    let by = author(&held, &provider)?;
    let version = version_of(&input.version, at.1)?;
    let (shown, state) = shown(&cdr, &credential, at.0, &version, END).await?;
    let relationship = match ended(shown, cdr_day()) {
        Ok(relationship) => relationship,
        Err(Unwritable::NotBegun | Unwritable::Role) => invalid!(end => "notBegun"),
    };
    let attempt = Attempt {
        by: Some(by.clone()),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: None,
    };
    let sent = InState::sent(&relationship, state);
    let saved = replace(&cdr, &credential, (&by, &version), &attempt, &sent).await;
    match saved {
        Ok(()) => Ok(back(at, "careEnded")),
        Err(error) => version_refused(&error, END),
    }
}

/// `DELETE /patients/{ehr_id}/care/{uid}`: removes a relationship written in
/// error and goes back to the list.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `version` when
/// a newer version was saved meanwhile, and `cdr` for any other refusal or
/// failure of the CDR.
pub async fn remove(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(at): Path<(Uuid, Uuid)>,
    Valid(input): Valid<VersionInput>,
) -> laravel::Result<Redirect> {
    let by = author(&held, &provider)?;
    let version = version_of(&input.version, at.1)?;
    let attempt = Attempt {
        by: Some(by.clone()),
        replaces: &input.version,
        change: AuditChangeType::Deleted,
        reason: None,
    };
    let history = cdr.relationship_history(&credential, at.1);
    match find(&cdr, &credential, at.0, at.1).await {
        Ok(Some(_)) => {
            let removal = Change {
                kind: AuditChangeType::Deleted,
                replaces: Some(version),
                state: VersionLifecycleState::Deleted,
                data: None,
            };
            if let Err(error) = cdr.commit_care(&credential, &by, removal).await
                && !attempt.removed(&error, history).await
            {
                return version_refused(&error, REMOVE);
            }
        }
        // The list no longer holds one that is removed, as after a removal whose answers were lost.
        Ok(None) => {
            if !attempt.recorded(history).await {
                laravel::abort!(404);
            }
        }
        Err(error) => return version_refused(&error, REMOVE),
    }
    Ok(Redirect::to(format!("/patients/{}/care", at.0)).with(NOTICE, "careRemoved"))
}

/// The way back to the page of the relationship, with `notice` said once.
fn back((ehr_id, uid): (Uuid, Uuid), notice: &'static str) -> Redirect {
    Redirect::to(format!("/patients/{ehr_id}/care/{uid}")).with(NOTICE, notice)
}
