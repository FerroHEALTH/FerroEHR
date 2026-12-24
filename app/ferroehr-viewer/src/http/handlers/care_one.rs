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
use laravel::validation::invalid;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::care::{Span, subject_of};
use crate::cdr::care_edit::{Unwritable, Written, edited, ended};
use crate::cdr::care_write::CareRole;
use crate::cdr::parties::object_id;
use crate::cdr::party_name::party_name;
use crate::cdr::stored_relationship::Resource;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::care::period_accepted;
use crate::http::handlers::lost_answer::{Attempt, Writer, committer};
use crate::http::handlers::record::header;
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
) -> Result<Option<PartyRelationship>, CdrError> {
    let Some(subject) = subject_of(&cdr.ehr_status(credential, ehr_id).await?) else {
        return Ok(None);
    };
    let span = Span {
        at: None,
        all: true,
    };
    let id = uid.to_string();
    Ok(cdr
        .care_relationships(credential, &subject, span)
        .await?
        .into_iter()
        .find(|relationship| {
            relationship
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
        cdr.record(&credential, ehr_id),
        find(&cdr, &credential, ehr_id, uid),
        cdr.relationship_history(&credential, Resource::Care, uid),
    );
    let record = header(head)?;
    let relationship = match found {
        Ok(None) => laravel::abort!(404),
        Ok(Some(relationship)) => {
            let read = cdr.carer(&credential, &relationship.target).await;
            let carer = Part::of("a carer", read, |party| party_name(&party));
            Ok(Detail::of(&relationship, carer, cdr_day()))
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

/// Commits `relationship` as the version of the relationship `uid` after the
/// one `attempt` replaces.
///
/// # Errors
/// Returns the errors of [`Cdr::change_relationship`], but for a refusal
/// of a write the CDR holds already.
async fn replace(
    cdr: &Cdr,
    credential: &Credential,
    (ehr_id, uid): (Uuid, Uuid),
    attempt: &Attempt<'_>,
    relationship: &PartyRelationship,
) -> Result<(), CdrError> {
    let sent = cdr
        .change_relationship(
            credential,
            Resource::Care,
            uid,
            attempt.replaces,
            relationship,
        )
        .await;
    if let Err(error) = sent
        && attempt
            .landed(
                &error,
                relationship,
                cdr.relationship_history(credential, Resource::Care, uid),
                |_| async {
                    let held = find(cdr, credential, ehr_id, uid).await?;
                    held.ok_or(CdrError::Shape)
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

/// The relationship a write starts from.
///
/// # Errors
/// Fails with a `404` when the subject has none of that id, and fails
/// validation with `cdr` when the CDR refuses or fails a read.
async fn stored(
    cdr: &Cdr,
    credential: &Credential,
    (ehr_id, uid): (Uuid, Uuid),
    write: &'static str,
) -> laravel::Result<PartyRelationship> {
    match find(cdr, credential, ehr_id, uid).await {
        Ok(Some(relationship)) => Ok(relationship),
        Ok(None) => laravel::abort!(404),
        Err(error) => version_refused(&error, write),
    }
}

/// `PUT /patients/{ehr_id}/care/{uid}`: commits the posted role and period
/// as the version after the one the sheet was drawn from; a part that is as
/// stored goes back as stored.
///
/// # Errors
/// Fails with a `404` as [`show`] does; fails validation with `until` for a
/// last day before the first or a period the access policy refuses, `role` for a relationship that holds no role
/// to replace, `version` when a newer version was saved meanwhile, and `cdr`
/// for any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(at): Path<(Uuid, Uuid)>,
    Valid(input): Valid<ChangeInput>,
) -> laravel::Result<Redirect> {
    if let (Some(from), Some(until)) = (input.from, input.until)
        && until < from
    {
        invalid!(until => "until");
    }
    let written = Written {
        role: input.role(),
        from: input.from,
        until: input.until,
    };
    let Ok(relationship) = edited(stored(&cdr, &credential, at, CHANGE).await?, &written) else {
        invalid!(role => "roleMissing");
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
    };
    let saved = replace(&cdr, &credential, at, &attempt, &relationship).await;
    match saved {
        Ok(()) => Ok(back(at, "careChanged")),
        Err(error) => {
            period_accepted(&error, input.until)?;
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
/// and `cdr` for any other refusal or failure of the CDR.
pub async fn end(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(at): Path<(Uuid, Uuid)>,
    Valid(input): Valid<VersionInput>,
) -> laravel::Result<Redirect> {
    let relationship = match ended(stored(&cdr, &credential, at, END).await?, cdr_day()) {
        Ok(relationship) => relationship,
        Err(Unwritable::NotBegun | Unwritable::Role) => invalid!(end => "notBegun"),
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
    };
    let saved = replace(&cdr, &credential, at, &attempt, &relationship).await;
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
    stored(&cdr, &credential, at, REMOVE).await?;
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
    };
    if let Err(error) = cdr
        .remove_care_relationship(&credential, at.1, &input.version)
        .await
        && !attempt
            .removed(
                &error,
                cdr.relationship_history(&credential, Resource::Care, at.1),
            )
            .await
    {
        return version_refused(&error, REMOVE);
    }
    Ok(Redirect::to(format!("/patients/{}/care", at.0)).with(NOTICE, "careRemoved"))
}

/// The way back to the page of the relationship, with `notice` said once.
fn back((ehr_id, uid): (Uuid, Uuid), notice: &'static str) -> Redirect {
    Redirect::to(format!("/patients/{ehr_id}/care/{uid}")).with(NOTICE, notice)
}
