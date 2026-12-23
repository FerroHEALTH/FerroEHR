// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype summary lists, **our own extension** beside the id lists of
//! [`super::archetype`]: each stored archetype with its concept, lifecycle
//! state, upload time and the templates that use it (#7896).
//!
//! No openEHR ITS-REST operation governs these routes: the released
//! Definition API puts no archetype on the wire. They mount with the other
//! archetype routes and share their authentication, audit and paging.

use axum::response::Response;
use http::StatusCode;
use serde::Serialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use ferroehr::service::definition::summary::ArchetypeSummary;

use super::archetype::page;
use crate::api::refusals::{ResponseMap, json_responses};
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;

/// The summary routes as a native `utoipa-axum` router (group-relative
/// paths); every operation runs through
/// [`guarded_dispatch`](crate::api::guarded_dispatch) onto its handler.
pub(crate) fn summary_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(definition_archetype_adl14_summaries))
        .routes(routes!(definition_archetype_adl2_summaries))
}

/// One stored archetype on the wire.
#[derive(Debug, Serialize, utoipa::ToSchema)]
struct Summary {
    /// The archetype id as stored, case preserved.
    archetype_id: String,
    /// The text of the archetype's concept code in its original language;
    /// absent when its terminology defines no such term.
    #[serde(skip_serializing_if = "Option::is_none")]
    concept: Option<String>,
    /// `RESOURCE_DESCRIPTION.lifecycle_state`; absent when the archetype has
    /// no description.
    #[serde(skip_serializing_if = "Option::is_none")]
    lifecycle_state: Option<String>,
    /// When the CDR stored the archetype, RFC 3339.
    #[schema(value_type = String, format = DateTime)]
    created_timestamp: jiff::Timestamp,
    /// The ids of the stored templates that use the archetype, ascending;
    /// empty when none does.
    templates: Vec<String>,
}

/// The list cursor, the id lists' own `offset` and `fetch`.
#[derive(Debug, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[expect(
    dead_code,
    reason = "read by the OpenAPI document only; the handler parses the query"
)]
struct Cursor {
    /// 0-based offset into the list (absent = from the first item).
    offset: Option<u64>,
    /// Number of archetypes to return from `offset` (absent or `0` = all).
    fetch: Option<u64>,
}

/// The answers a summary list can give besides its `200`.
struct SummaryRefusal;

impl utoipa::IntoResponses for SummaryRefusal {
    fn responses() -> ResponseMap {
        json_responses(&[
            (400, "`offset` or `fetch` is not a non-negative integer."),
            (401, "Unauthenticated (auth enabled, no valid principal)."),
            (406, "The list is served as `application/json` only."),
        ])
    }
}

impl From<ArchetypeSummary> for Summary {
    fn from(summary: ArchetypeSummary) -> Self {
        Self {
            archetype_id: summary.archetype_id,
            concept: summary.concept,
            lifecycle_state: summary.lifecycle_state,
            created_timestamp: summary.created_timestamp,
            templates: summary.templates,
        }
    }
}

guarded_handler! {
    /// List the stored ADL 1.4 archetypes with their facts
    /// (`GET /definition/archetype/adl1.4/summaries`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/definition/archetype/adl1.4/summaries", tag = "definition-archetype",
        params(Cursor),
        responses(
            (status = 200, description = "The stored ADL 1.4 archetypes in id \
                                          order, each with its concept, lifecycle \
                                          state, upload time and the templates \
                                          that use it; `[]` on an empty store.",
             body = Vec<Summary>),
            SummaryRefusal
        )
    )]
    definition_archetype_adl14_summaries => archetype_adl14_summaries
}

guarded_handler! {
    /// List the stored ADL 2 archetypes with their facts
    /// (`GET /definition/archetype/adl2/summaries`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/definition/archetype/adl2/summaries", tag = "definition-archetype",
        params(Cursor),
        responses(
            (status = 200, description = "The stored `AUTHORED_ARCHETYPE`s in HRID \
                                          order, each with its concept, lifecycle \
                                          state, upload time and the templates \
                                          that use it; `[]` on an empty store.",
             body = Vec<Summary>),
            SummaryRefusal
        )
    )]
    definition_archetype_adl2_summaries => archetype_adl2_summaries
}

/// The `definition_archetype_adl14_summaries` operation.
async fn archetype_adl14_summaries(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let page = page(parts.query.as_deref())?;
    let summaries = state.backend().archetype_summaries_adl14(page).await?;
    let wire: Vec<Summary> = summaries.into_iter().map(Summary::from).collect();
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &wire,
    ))
}

/// The `definition_archetype_adl2_summaries` operation.
async fn archetype_adl2_summaries(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let page = page(parts.query.as_deref())?;
    let summaries = state.backend().archetype_summaries_adl2(page).await?;
    let wire: Vec<Summary> = summaries.into_iter().map(Summary::from).collect();
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &wire,
    ))
}
