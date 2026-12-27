// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's status: `GET /patients/{ehr_id}/status` draws the current
//! `EHR_STATUS` with its versions, and `PUT /patients/{ehr_id}/status` saves
//! a new version of it.
//!
//! The path holds the EHR id the CDR minted and nothing else; the subject id
//! travels only in the body of a save. A refusal comes back to the sheet as
//! the `cdr` error, a version that is no longer the latest as the `version`
//! error. No subject id or reason reaches a log line.

use axum::Extension;
use axum::extract::Path;
use http::StatusCode;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::AuditChangeType;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::chosen_or_kept;
use crate::cdr::status::{MODIFICATION, audit_details};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::lost_answer::{Attempt, InState, Writer, committer};
use crate::http::handlers::record::header_beside;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::http::middleware::readable_record::turned_from;
use crate::views::composition::revisions;
use crate::views::lifecycle::States;
use crate::views::part::Part;
use crate::views::status::{EhrFacts, Status};
use crate::views::user::Signed;

/// The status write, as the log names it.
const SAVE_STATUS: &str = "save an EHR status";

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/status", show);
    route.put("/patients/{ehr_id}/status", update);
}

/// A new version of the status as the sheet posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct StatusInput {
    /// The version the sheet was drawn from, the one the save replaces.
    #[validate(required.message("version"))]
    version: String,
    /// `is_queryable`.
    #[serde(default)]
    queryable: bool,
    /// `is_modifiable`.
    #[serde(default)]
    modifiable: bool,
    /// The namespace of the subject reference.
    namespace: Option<String>,
    /// A new subject id; empty keeps the stored one.
    subject: Option<String>,
    /// The lifecycle state of the new version, a code of the openEHR
    /// "version lifecycle state" group; empty keeps the one it has.
    lifecycle: Option<String>,
    /// Why the status changes, the version's audit description.
    // NOTE: ITS-REST 1.1.0 overview, "openehr-audit-details": the reason travels as a quoted
    // header value, which ends at a double quote and carries visible ASCII as text.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength"),
        regex(r"\A[ !#-~]*\z").message("reasonText")
    )]
    reason: String,
}

impl std::fmt::Debug for StatusInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusInput")
            .field("queryable", &self.queryable)
            .field("modifiable", &self.modifiable)
            .field("subject", &self.subject.is_some())
            .finish_non_exhaustive()
    }
}

/// The lifecycle state of the version of `status`, the status of the EHR
/// `ehr_id`, `None` for one that did not read.
pub(super) async fn status_states(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    status: Option<&EhrStatus>,
) -> Option<Part<States>> {
    let uid: VersionUid = status?.uid.as_ref()?.value().parse().ok()?;
    let state = cdr.ehr_status_state(credential, ehr_id, &uid).await;
    Some(Part::of("EHR status version", state, States::from))
}

/// `GET /patients/{ehr_id}/status`: the record's current `EHR_STATUS`, the
/// facts of its `EHR` and the versions of the status, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let (head, status, history, ehr) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.ehr_status(&credential, ehr_id),
        cdr.ehr_status_history(&credential, ehr_id),
        cdr.ehr(&credential, ehr_id),
    );
    if let Some(page) = turned_from(&cdr, &credential, ehr_id, &status).await? {
        return Ok(page);
    }
    let record = header_beside(head, false)?;
    let lifecycle = status_states(&cdr, &credential, ehr_id, status.as_ref().ok()).await;
    Ok(inertia::render(
        "Record/Status",
        props! {
            ehrId => ehr_id,
            record => record,
            status => Part::of("EHR status", status, |status| Status::from(&status)),
            states => lifecycle,
            ehr => Part::of("EHR", ehr, |ehr| EhrFacts::from(&ehr)),
            revisions => Part::of("EHR status history", history, |history| revisions(&history)),
            now => jiff::Timestamp::now().to_string(),
        },
    )
    .into_response())
}

/// The text of `value` with its surrounding white space removed, or `None`
/// when nothing is left.
fn given(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// What a form changes of a status.
#[derive(Clone)]
pub(super) struct StatusChange {
    /// `is_queryable`.
    pub(super) queryable: bool,
    /// `is_modifiable`.
    pub(super) modifiable: bool,
    /// The namespace of the subject reference.
    pub(super) namespace: Option<String>,
    /// A new subject id; empty keeps the stored one.
    pub(super) subject: Option<String>,
}

impl std::fmt::Debug for StatusChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusChange")
            .field("queryable", &self.queryable)
            .field("modifiable", &self.modifiable)
            .finish_non_exhaustive()
    }
}

/// A subject id without its namespace, or a namespace without an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a subject reference takes its namespace and its id")]
pub(super) struct HalfSubject;

/// `status` with the switches and the subject of `change`: an empty subject
/// id keeps the stored id under the posted namespace.
///
/// # Errors
/// Returns [`HalfSubject`] when a subject id comes without a namespace, or a
/// namespace for a status with no subject and no new id.
pub(super) fn changed(
    mut status: EhrStatus,
    change: StatusChange,
) -> Result<EhrStatus, HalfSubject> {
    status.is_queryable = change.queryable;
    status.is_modifiable = change.modifiable;
    let namespace = given(change.namespace);
    let subject = given(change.subject);

    status.subject.external_ref = match (namespace, subject, status.subject.external_ref.take()) {
        (Some(namespace), Some(id), _) => Some(Box::new(PartyRef {
            namespace: namespace.clone(),
            r#type: String::from("PERSON"),
            id: ObjectId::GenericId(GenericId {
                value: id,
                scheme: namespace,
            }),
        })),
        (Some(namespace), None, Some(mut reference)) => {
            reference.namespace = namespace;
            Some(reference)
        }
        (None, None, None) => None,
        (None, _, _) | (Some(_), None, None) => return Err(HalfSubject),
    };
    Ok(status)
}

/// `PUT /patients/{ehr_id}/status`: saves the posted status as the version
/// after the one the sheet was drawn from.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved since the
/// sheet was drawn, with `subject` for a subject id without its namespace,
/// with `lifecycle` for a state the new version cannot have, with `reason`
/// for a reason no header carries, and with `cdr` for any other
/// refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    (Signed(credential), Extension(held), provider): Writer,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<StatusInput>,
) -> laravel::Result<Redirect> {
    let reason = input.reason.trim();
    let Ok(audit) = audit_details(MODIFICATION, reason) else {
        invalid!(reason => "reasonText");
    };
    let Ok(replaced) = input.version.parse::<VersionUid>() else {
        invalid!(version => "stale");
    };
    let shown = match cdr.ehr_status_version(&credential, ehr_id, &replaced).await {
        Ok(shown) => shown,
        Err(error) => return version_refused(&error, SAVE_STATUS),
    };
    let Some(state) = chosen_or_kept(shown.state, input.lifecycle.as_deref()) else {
        invalid!(lifecycle => "lifecycle");
    };
    let Some(shown) = shown.content else {
        invalid!(version => "stale");
    };
    let change = StatusChange {
        queryable: input.queryable,
        modifiable: input.modifiable,
        namespace: input.namespace,
        subject: input.subject,
    };
    let Ok(status) = changed(shown, change) else {
        invalid!(subject => "both");
    };
    let attempt = Attempt {
        by: committer(&held, &provider),
        replaces: &input.version,
        change: AuditChangeType::Modification,
        reason: Some(reason),
    };
    if let Err(error) = cdr
        .update_ehr_status(&credential, ehr_id, &input.version, &status, state, &audit)
        .await
        && attempt
            .landed(
                &error,
                &InState::sent(&status, state),
                cdr.ehr_status_history(&credential, ehr_id),
                |version| committed(&cdr, &credential, ehr_id, version),
            )
            .await
            .is_none()
    {
        return version_refused(&error, SAVE_STATUS);
    }
    Ok(Redirect::to(format!("/patients/{ehr_id}/status")).with(NOTICE, "statusSaved"))
}

/// The `EHR_STATUS` of the record `ehr_id` that `version` holds.
async fn committed(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    version: String,
) -> Result<InState<EhrStatus>, CdrError> {
    let uid: VersionUid = version.parse().map_err(|_no_version_id| CdrError::Shape)?;
    InState::held(cdr.ehr_status_version(credential, ehr_id, &uid).await?)
}

/// The form error for a new version the CDR refused, `write` naming it in
/// the log: a `412` is a newer version saved since the form was drawn,
/// anything else the failure's code.
///
/// # Errors
/// Always fails validation, with `version` or `cdr`.
pub fn version_refused<T>(error: &CdrError, write: &'static str) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}
