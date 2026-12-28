// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships.
//!
//! `GET /patients/{ehr_id}/care` lists the subject's care relationships live
//! on a day, or every one, each with its carer's name, `POST` there adds one,
//! and `GET /care-roles` lists the care roles one may take.
//!
//! The path holds the EHR id the CDR minted, and the query the day and the
//! switch for ended relationships; the subject reference is read from the
//! record's `EHR_STATUS` on the server and never reaches the page. No carer
//! name reaches a log line.

use std::collections::BTreeMap;

use axum::Extension;
use axum::extract::{Path, Query};
use ferrohealth_session::record::Held;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::care::{Care, subject_of};
use crate::cdr::care_write::{CareRole, NewCare};
use crate::cdr::contribute::{Committer, Provider};
use crate::cdr::parties::{PartyKind, id_text, object_id};
use crate::cdr::party_name::party_name;
use crate::cdr::{Cdr, CdrError, Credential, Failure, FailureKind};
use crate::config::Site;
use crate::http::handlers::care_one::cdr_day;
use crate::http::handlers::lost_answer::{Writer, committer};
use crate::http::handlers::record::header_beside;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::http::middleware::readable_record::turned_from;
use crate::terminology::Terminology;
use crate::views::care::{Judged, Outlasts, Row, Span, State};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/care", index);
    route.post("/patients/{ehr_id}/care", store);
    route.get("/care-roles", roles);
}

/// The day and the switch the list is read with.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CareQuery {
    /// The day the relationships are live on, today when absent.
    at: Option<Date>,
    /// The ended relationships too.
    all: bool,
}

/// The class and id of the party `reference` names, which a read of it
/// goes by.
fn key(reference: &PartyRef) -> (String, String) {
    (
        reference.r#type.clone(),
        object_id(id_text(&reference.id)).to_owned(),
    )
}

/// What `cares` are judged by on the day `on`. The access policy is read only
/// when one that counts has ended, since it alone says how long access goes on
/// after an end.
pub(crate) async fn judged(
    cdr: &Cdr,
    credential: &Credential,
    cares: &[Care],
    on: Date,
) -> Judged {
    let ended = |care: &Care| care.counts && Span::of(&care.relationship, on).state == State::Ended;
    let outlasts = if cares.iter().any(ended) {
        match cdr.care_grace(credential).await {
            Ok(grace) => Outlasts::By(grace),
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "access policy", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Outlasts::Unread
            }
        }
    } else {
        Outlasts::By(None)
    };
    Judged { on, outlasts }
}

/// The rows of `cares` as they are `judged`, each carer read once by its class
/// and id.
async fn rows(
    cdr: &Cdr,
    credential: &Credential,
    cares: &[&Care],
    judged: &Judged,
) -> Vec<Row> {
    let targets: BTreeMap<_, &PartyRef> = cares
        .iter()
        .map(|care| &care.relationship.target)
        .map(|target| (key(target), target))
        .collect();
    let names: BTreeMap<_, Part<String>> =
        futures::future::join_all(targets.into_iter().map(|(target, reference)| async move {
            let read = cdr.carer(credential, reference).await;
            (
                target,
                Part::of("a carer", read, |party| party_name(&party)),
            )
        }))
        .await
        .into_iter()
        .collect();
    cares
        .iter()
        .filter_map(|care| {
            let carer = names.get(&key(&care.relationship.target))?.clone();
            Some(Row::of(care, carer, judged))
        })
        .collect()
}

/// `GET /patients/{ehr_id}/care`: the subject's care relationships on the
/// day the query names, with each carer's name; `None` for a record whose
/// status refers to no subject.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<CareQuery>,
) -> laravel::Result<Response> {
    let (head, status) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.ehr_status(&credential, ehr_id),
    );
    if let Some(page) = turned_from(&cdr, &credential, ehr_id, &status).await? {
        return Ok(page);
    }
    let record = header_beside(head, false)?;
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let today = laravel::now().timestamp().to_zoned_datetime(zone).date();
    let on = query.at.unwrap_or_else(cdr_day);
    let read = match status.map(|status| subject_of(&status)) {
        Ok(Some(subject)) => cdr
            .care_relationships(&credential, &subject)
            .await
            .map(Some),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    };
    let mut unsure = false;
    let care = match read {
        Ok(Some(all)) => {
            let judged = judged(&cdr, &credential, &all, on).await;
            unsure = all.iter().any(|care| judged.unsure(care));
            let shown: Vec<&Care> = all
                .iter()
                .filter(|care| {
                    query.all || matches!(judged.stands(care).0, State::Live | State::Grace)
                })
                .collect();
            Part::Read {
                value: Some(rows(&cdr, &credential, &shown, &judged).await),
            }
        }
        other => Part::of("care relationships", other, |_none| None),
    };
    Ok(inertia::render(
        "Record/Care",
        props! {
            ehrId => ehr_id,
            record => record,
            care => care,
            unsure => unsure,
            at => on.to_string(),
            today => today.to_string(),
            all => query.all,
            now => jiff::Timestamp::now().to_string(),
        },
    )
    .into_response())
}

/// The care roles the sheet offers, or how their read failed.
#[derive(Debug, Serialize)]
pub struct Offered {
    /// The roles, by their text.
    roles: Vec<CareRole>,
    /// The URL of the value set they are from; `None` when the read of the
    /// access policy failed.
    set: Option<String>,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

impl Offered {
    /// No roles, for the `failure` to read `set`.
    fn unread(set: Option<String>, failure: Failure) -> Self {
        if failure.kind != FailureKind::Off {
            tracing::warn!(read = "care roles", kind = ?failure.kind, status = ?failure.status, "a read for a form failed");
        }
        Self {
            roles: Vec::new(),
            set,
            failure: Some(failure),
        }
    }
}

/// `GET /care-roles`: the care roles a relationship may take.
pub async fn roles(
    cdr: Inject<Cdr>,
    terminology: Inject<Terminology>,
    Signed(credential): Signed,
) -> Json<Offered> {
    let set = match cdr.care_role_set(&credential).await {
        Ok(set) => set,
        Err(error) => return Json(Offered::unread(None, error.failure())),
    };
    Json(match terminology.care_roles(&set).await {
        Ok(roles) => Offered {
            roles,
            set: Some(set),
            failure: None,
        },
        Err(failure) => Offered::unread(Some(set), failure),
    })
}

/// The class of a carer the sheet offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CarerKind {
    /// `PERSON`.
    Person,
    /// `GROUP`, whose members hold the relationship.
    Group,
    /// `ORGANISATION`, a unit whose members hold the relationship.
    Organisation,
}

impl From<CarerKind> for PartyKind {
    fn from(kind: CarerKind) -> Self {
        match kind {
            CarerKind::Person => Self::Person,
            CarerKind::Group => Self::Group,
            CarerKind::Organisation => Self::Organisation,
        }
    }
}

/// A care relationship as the sheet posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct CareInput {
    /// The carer's party.
    #[validate(required.message("carer"))]
    carer: Uuid,
    /// The carer's class.
    #[validate(required.message("carer"))]
    kind: CarerKind,
    /// The care role's code.
    #[validate(required.message("role"))]
    role: String,
    /// The care role's text.
    #[validate(required.message("role"))]
    role_text: String,
    /// The terminology of the care role's code.
    #[validate(required.message("role"))]
    role_terminology: String,
    /// The `ORGANISATION` in whose care the relationship is.
    #[validate(required.message("provider"))]
    provider: Uuid,
    /// The first day.
    #[validate(required.message("from"))]
    from: Date,
    /// The last day, open when empty.
    until: Sometimes<Option<Date>>,
}

impl std::fmt::Debug for CareInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CareInput")
            .field("kind", &self.kind)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// `POST /patients/{ehr_id}/care`: adds a care relationship to the record's
/// subject and goes back to the list.
///
/// # Errors
/// Fails validation with `until` for a last day before the first or a period
/// the access policy refuses, `carer` for the subject itself, `subject` for a
/// record whose status refers to none or to no `PERSON` the user may read, and `cdr`, the failure's code, when the CDR refuses or fails a
/// call.
pub async fn store(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<CareInput>,
) -> laravel::Result<Redirect> {
    let Sometimes::Present(until) = input.until else {
        invalid!(until => "missing");
    };
    if until.is_some_and(|until| until < input.from) {
        invalid!(until => "until");
    }
    let by = author(&held, &provider)?;
    let person = match cdr.ehr_status(&credential, ehr_id).await {
        Ok(status) => match subject_of(&status) {
            Some(subject) => cdr.person_of(&credential, &subject).await,
            None => Ok(None),
        },
        Err(error) => Err(error),
    };
    let person = match person {
        Ok(Some(person)) => person,
        Ok(None) => invalid!(subject => "subject"),
        Err(error) => return refused(&error),
    };
    if person == input.carer {
        invalid!(carer => "carerSelf");
    }
    let care = NewCare {
        carer: input.carer,
        kind: input.kind.into(),
        role: CareRole {
            text: input.role_text,
            code: input.role,
            terminology: input.role_terminology,
        },
        provider: input.provider,
        from: input.from,
        until,
    };
    match cdr
        .add_care_relationship(&credential, &by, person, &care)
        .await
    {
        Ok(()) => Ok(Redirect::to(format!("/patients/{ehr_id}/care")).with(NOTICE, "careAdded")),
        Err(error) => {
            period_accepted(&error, until)?;
            refused(&error)
        }
    }
}

/// Who commits, whom a contribution has to name.
///
/// # Errors
/// Fails validation with `cdr` for a session that names no user.
pub(crate) fn author(held: &Held, provider: &Provider) -> laravel::Result<Committer> {
    let Some(committer) = committer(held, provider) else {
        invalid!(cdr => "forbidden");
    };
    Ok(committer)
}

/// Fails the `until` of a form whose write the CDR refused for its period:
/// the access policy asks for an end where the form gives none, or allows a
/// shorter period than the form's. Any other refusal passes.
///
/// # Errors
/// Fails validation with `until` for a refused period.
pub fn period_accepted(error: &CdrError, until: Option<Date>) -> laravel::Result<()> {
    if error.refuses("/time_validity") {
        invalid!(until => if until.is_none() { "untilNeeded" } else { "untilRefused" });
    }
    Ok(())
}

/// The form error for a write the CDR refused: the failure's code.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "add a care relationship", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}
