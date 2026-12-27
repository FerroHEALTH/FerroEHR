// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about (#8277), **our own extension**.
//!
//! `GET {extensions}/ehr/{ehr_id}/subject` answers the subject of one EHR with
//! the name, date of birth and sex a page needs to say whose record it shows,
//! to exactly the caller who may read that EHR's `EHR_STATUS`: the route meets
//! the same role, scope and access evaluator, and reads the status itself
//! ([`ferroehr::service::ehr::subject`]). The read is an access of the EHR, and
//! the `PERSON` it disclosed gets an access record of its own. No openEHR
//! ITS-REST operation governs it.

use axum::response::Response;
use ferroehr::access_log::member::PartyClass;
use ferroehr::party_binding::card::Untold;
use ferroehr::privacy::masked;
use ferroehr::service::ehr::subject::RecordSubject;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::refusals::{ResponseMap, json_responses};
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::version_id::parse_ehr_id;
use crate::state::AppState;
use crate::system_log::served::AuditServedParties;

/// The subject route, mounted on the extension surface.
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(ehr_subject_get))
}

/// The answers the subject read can give besides its `200`, as one response
/// map for the OpenAPI document.
struct SubjectRefusal;

impl utoipa::IntoResponses for SubjectRefusal {
    fn responses() -> ResponseMap {
        json_responses(&[
            (400, "`ehr_id` is not a UUID."),
            (401, "No valid credential."),
            (
                403,
                "The access evaluator refuses the caller this EHR, naming its \
                 `refused-*` code, or the role, scope or ABAC layer refuses the read, \
                 as on `EHR_STATUS`.",
            ),
            (
                404,
                "No such EHR, or an EHR an EHDS restriction or opt-out hides from the \
                 caller.",
            ),
        ])
    }
}

/// The answer.
#[derive(serde::Serialize)]
struct Answer {
    /// The EHR id.
    ehr_id: uuid::Uuid,
    /// The current `EHR_STATUS.is_queryable`.
    is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    is_modifiable: bool,
    /// The subject's id, all but its last characters masked.
    #[serde(skip_serializing_if = "Option::is_none")]
    subject_id: Option<String>,
    /// The subject's `external_ref.namespace`.
    #[serde(skip_serializing_if = "Option::is_none")]
    subject_namespace: Option<String>,
    /// The subject's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Why the name is absent, when the `PERSON` holds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    name_unknown: Option<Untold>,
    /// The subject's date of birth.
    #[serde(skip_serializing_if = "Option::is_none")]
    birth_date: Option<String>,
    /// The subject's sex.
    #[serde(skip_serializing_if = "Option::is_none")]
    sex: Option<String>,
    /// Since when the EHR is archived, whole or in part.
    #[serde(skip_serializing_if = "Option::is_none")]
    archived_at: Option<String>,
    /// The other EHRs of the same person the caller may read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    other_ehrs: Vec<uuid::Uuid>,
    /// Since when somebody has to decide whose documents of this record are.
    #[serde(skip_serializing_if = "Option::is_none")]
    under_review_since: Option<String>,
}

guarded_handler! {
    /// Read whom an EHR is about (`GET /ehr/{ehr_id}/subject`).
    ///
    /// **Our own extension, no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/subject", tag = "EHR_STATUS",
        params(("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`.")),
        responses(
            (status = 200, description = "`is_queryable` and `is_modifiable` of the current \
                                          EHR_STATUS, the id of its subject masked to its \
                                          last four characters with its namespace, and the \
                                          `name`, `birth_date` and `sex` of the subject's \
                                          `PERSON` at the `[authz.party_binding.patient]` \
                                          paths, or the `name` alone from the identities of a \
                                          `PERSON` of another template. `name_unknown` says why \
                                          a `PERSON` that holds a name shows none: `several` \
                                          names and no single legal one, or a name in `parts`. \
                                          A subject this server shows no `PERSON` for carries \
                                          none of the four. \
                                          `archived_at` says since when the EHR is \
                                          archived, whole or in part, and is absent when \
                                          it is not; AQL answers none of what is archived. \
                                          `other_ehrs` lists the ids of the other EHRs of \
                                          the same person that the caller may read, as \
                                          after a merge at the patient index, and is \
                                          absent when there is none to tell. \
                                          `under_review_since` says since when somebody has \
                                          to decide whose documents of this record are, \
                                          after a merge of its subject with another person \
                                          was undone; it is our own mark, since no \
                                          specification has one, and names nobody.",
             body = serde_json::Value,
             example = json!({ "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                 "is_queryable": true, "is_modifiable": true,
                 "subject_id": "****1398", "subject_namespace": "demographic",
                 "name": "Ada Example", "birth_date": "1971-03-04", "sex": "Female" })),
            SubjectRefusal
        )
    )]
    ehr_subject_get => |state, parts| async move { read(&state, &parts).await }
}

/// The `ehr_subject_get` operation.
async fn read(state: &AppState, parts: &RequestParts) -> Result<Response, RestError> {
    let ehr_id = parts.path.get("ehr_id").ok_or_else(|| {
        RestError::from(ApiError::Internal(
            "missing path parameter `ehr_id`".to_owned(),
        ))
    })?;
    let ehr_id = parse_ehr_id(ehr_id)?;
    let about = state.backend().record_subject(ehr_id).await?;
    let person = about.person.map(|person| (person.0, PartyClass::Person));
    let mut response =
        negotiate::body::respond(&parts.headers, StatusCode::OK, &answer(ehr_id.0, about));
    AuditServedParties::add(&mut response, person);
    Ok(response)
}

/// The answer that `about` is of the EHR `ehr_id`.
fn answer(ehr_id: uuid::Uuid, about: RecordSubject) -> Answer {
    let (subject_id, subject_namespace) = about
        .subject
        .map(|subject| (masked(&subject.id), subject.namespace))
        .unzip();
    Answer {
        ehr_id,
        is_queryable: about.is_queryable,
        is_modifiable: about.is_modifiable,
        subject_id,
        subject_namespace,
        name: about.card.name,
        name_unknown: about.card.untold,
        birth_date: about.card.birth_date,
        sex: about.card.sex,
        archived_at: about.archived_at.map(|at| at.to_string()),
        other_ehrs: about.other_ehrs.into_iter().map(|ehr| ehr.0).collect(),
        under_review_since: about.under_review_since.map(|at| at.to_string()),
    }
}
