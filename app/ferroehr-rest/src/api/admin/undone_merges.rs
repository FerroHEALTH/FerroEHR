// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN **undone merges** wire: what was written to the records of two
//! patients while they were merged, and a person's decision on each document,
//! **our own extension** (#8332).
//!
//! Undoing a merge at the patient index moves no document, since FerroEHR cannot
//! know whose one is. A document is left where it stands by a decision with its
//! reason. PMIR leaves the Consumer's handling to its capabilities (PMIR 1.6.0
//! §2:3.93.4.1.3), and no openEHR ITS-REST operation governs these routes.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the admin register bodies are genuinely open \
              operational JSON, not RM content"
)]

use std::collections::BTreeMap;

use axum::response::Response;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use ferroehr::service::demographic::identity_feed::undone::Review;

use super::body::{AdminRefusal, required_str};
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;
use crate::system_log::served::AuditServedEhrs;

/// The operation id of the list.
pub(crate) const LIST: &str = "admin_undone_merges_list";
/// The operation id of one review.
pub(crate) const READ: &str = "admin_undone_merge_get";
/// The operation id of a decision.
pub(crate) const DECIDE: &str = "admin_undone_merge_decide";

/// The undone merge routes, with **no ITS-REST contract** (module docs).
pub(crate) fn undone_merge_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(admin_undone_merges_list))
        .routes(routes!(admin_undone_merge_get))
        .routes(routes!(admin_undone_merge_decide))
}

guarded_handler! {
    /// List the undone merges, those with something to decide first
    /// (`GET /admin/pmir/undone-merges`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/admin/pmir/undone-merges", tag = "admin-identifiers",
        responses(
            (status = 200, description = "`{ \"undone_merges\": [...] }`: each with its \
                                          id, the patient index's `Patient.id` of the \
                                          person who was merged and of the survivor, from \
                                          when until when the merge stood, and `review`, \
                                          `open` while a person has to decide something, \
                                          `closed` once nothing is left. It is absent \
                                          until the merge was looked into.",
             body = serde_json::Value,
             example = json!({ "undone_merges": [{
                 "id": "0196f1f4-8c3a-7d2e-9b1a-3c5d7e9f1a2b",
                 "merged": "0196f1f4-8c3b-7a10-8f2e-4d6c8b0a2e4f",
                 "survivor": "0196f1f4-8c3c-7b21-9a3f-5e7d9c1b3f60",
                 "from": "2026-12-01T09:15:00Z",
                 "until": "2026-12-03T14:02:11Z",
                 "review": "open"
             }]})),
            AdminRefusal
        )
    )]
    admin_undone_merges_list as LIST => |state, parts| super::body::gated(state, parts, list)
}

guarded_handler! {
    /// Read what was written while a merge stood
    /// (`GET /admin/pmir/undone-merges/{merge_id}`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/admin/pmir/undone-merges/{merge_id}", tag = "admin-identifiers",
        params(("merge_id" = String, Path, description = "The undone merge's id.")),
        responses(
            (status = 200, description = "The merge with `state` (`open`, `decided`, \
                                          `nothing-written` or `cannot-tell`), \
                                          `cannot_tell` with why it cannot tell \
                                          everything, the two `records` with the query of \
                                          the access log that says who read each in that \
                                          time, and `documents`: every object of either \
                                          record with a version committed then, the \
                                          undecided first. A `mixed` one also has a \
                                          version from before or after that time. Each \
                                          version names its commit audit, and the system \
                                          and subject its `FEEDER_AUDIT` states, the \
                                          subject's id masked. `truncated` says that there \
                                          are more versions than one answer names: decide \
                                          on these and read again.",
             body = serde_json::Value),
            (status = 400, description = "`merge_id` is not a UUID.", body = serde_json::Value),
            (status = 404, description = "No such undone merge.", body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_undone_merge_get as READ => |state, parts| super::body::gated(state, parts, read)
}

guarded_handler! {
    /// Decide on documents written while a merge stood
    /// (`POST /admin/pmir/undone-merges/{merge_id}/decisions`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        post, path = "/admin/pmir/undone-merges/{merge_id}/decisions", tag = "admin-identifiers",
        params(("merge_id" = String, Path, description = "The undone merge's id.")),
        request_body(content = serde_json::Value,
                     description = "`{ \"decision\": \"leave\", \"objects\": [...], \
                                    \"reason\": … }`: the documents stay where they stand. \
                                    With no `objects` it closes a review that has no \
                                    document left to decide on. The reason is 1 to 1000 \
                                    characters and names no identifier.",
                     example = json!({
                         "decision": "leave",
                         "objects": ["0d6c7f1e-3b7a-4c2e-9f61-2a8e5d4c3b21"],
                         "reason": "written for the patient whose record this is"
                     })),
        responses(
            (status = 200, description = "The review as it stands after the decision, as \
                                          its read answers it.",
             body = serde_json::Value),
            (status = 400, description = "`merge_id` is not a UUID, the decision is not `leave`, `objects` is no \
                                          list of ids, or the reason is missing, empty or \
                                          longer than 1000 characters.",
             body = serde_json::Value),
            (status = 404, description = "No such undone merge, or the review names no \
                                          such document.",
             body = serde_json::Value),
            (status = 409, description = "Somebody has decided on one of them already, or \
                                          the review still has documents to decide on.",
             body = serde_json::Value),
            (status = 415, description = "The body is not `application/json`.",
             body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_undone_merge_decide as DECIDE => |state, parts| super::body::gated(state, parts, decide)
}

/// The `admin_undone_merges_list` operation.
async fn list(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let listed = state.backend().undone_merges().await?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &listed,
    ))
}

/// The `admin_undone_merge_get` operation.
async fn read(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let review = state.backend().undone_merge(merge_id(&parts)?).await?;
    Ok(answered(&parts, &review))
}

/// The `admin_undone_merge_decide` operation.
async fn decide(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let merge_id = merge_id(&parts)?;
    let body = negotiate::decode::json_value(&parts.headers, &parts.body)?;
    let decision = required_str(&body, "decision")?;
    if decision != "leave" {
        return Err(
            ApiError::BadRequest(format!("`decision` must be `leave`, got {decision:?}")).into(),
        );
    }
    let objects = objects(&body)?;
    let reason = required_str(&body, "reason")?;
    let review = Box::pin(
        state
            .backend()
            .undone_merge_leave(merge_id, &objects, reason),
    )
    .await?;
    Ok(answered(&parts, &review))
}

/// `review` as an answer that is recorded as a read of each EHR it names a
/// document of.
fn answered(parts: &RequestParts, review: &Review) -> Response {
    let mut response = negotiate::body::respond(&parts.headers, StatusCode::OK, review);
    let mut served: BTreeMap<Uuid, u64> = BTreeMap::new();
    for document in &review.documents {
        let versions = u64::try_from(document.versions.len()).unwrap_or(u64::MAX);
        let count = served.entry(document.ehr_id).or_default();
        *count = count.saturating_add(versions);
    }
    AuditServedEhrs::add(
        &mut response,
        served
            .into_iter()
            .map(|(ehr_id, count)| (ehr_id.to_string(), count)),
        BTreeMap::new(),
        None,
    );
    response
}

/// The objects a decision names, none when it names no member.
fn objects(body: &serde_json::Value) -> Result<Vec<Uuid>, RestError> {
    let refused = || {
        RestError::from(ApiError::BadRequest(
            "`objects` must be a list of the versioned object ids to decide on".to_owned(),
        ))
    };
    match body.get("objects") {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(serde_json::Value::Array(ids)) => ids
            .iter()
            .map(|id| {
                id.as_str()
                    .and_then(|id| id.parse().ok())
                    .ok_or_else(refused)
            })
            .collect(),
        Some(_) => Err(refused()),
    }
}

/// The `merge_id` path parameter; one that is no UUID names no merge.
fn merge_id(parts: &RequestParts) -> Result<Uuid, RestError> {
    let id = parts.path.get("merge_id").ok_or_else(|| {
        RestError::from(ApiError::Internal(
            "missing path parameter `merge_id`".to_owned(),
        ))
    })?;
    id.parse().map_err(|_unparsable| {
        RestError::from(ApiError::BadRequest("`merge_id` is not a UUID".to_owned()))
    })
}
