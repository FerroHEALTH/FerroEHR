// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The categories of data in force (#8158), **our own extension**.
//!
//! `GET {extensions}/access/categories` answers the category map the access
//! evaluator reads a directive's categories through: each category with the
//! templates and root archetypes that hold its data, the templates of this
//! store it covers, and the ones no entry names. The `audit-categories`
//! register answers the document an administrator wrote, which is empty while
//! the shipped map applies; this is what applies.
//!
//! The answer is the deployment's configuration and names no record, so any
//! authenticated caller reads it, the person who restricts their own data
//! included ([`crate::extensions::access::authz`]). No openEHR ITS-REST
//! operation governs it.

use axum::response::Response;
use http::StatusCode;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;

/// The categories route, mounted on the extension surface.
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(access_categories))
}

guarded_handler! {
    /// The categories of data in force (`GET /access/categories`).
    ///
    /// **Our own extension, no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get,
        path = "/access/categories",
        tag = "audit",
        responses(
            (status = 200, description = "`version`: the version of the \
                                          `audit-categories` register, `0` for the \
                                          default; `source`: whose entries apply, \
                                          `declared` (the deployment's own), `shipped` \
                                          (FerroEHR's) or `none`; `categories`: each \
                                          priority category of EHDS Art. 14(1) and each \
                                          national one, with the `templates` and root \
                                          `archetypes` mapped to it and the \
                                          `stored_templates` it covers; \
                                          `unmapped_templates`: the stored templates no \
                                          entry names, whose compositions no category \
                                          covers.",
             body = serde_json::Value,
             example = json!({
                 "version": 0,
                 "source": "shipped",
                 "categories": [{
                     "system": "http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs",
                     "code": "Laboratory-Reports",
                     "templates": ["generic lab test result example simple"],
                     "archetypes": [],
                     "stored_templates": []
                 }],
                 "unmapped_templates": ["Vital signs"]
             })),
            (status = 401, description = "No valid credential.", body = serde_json::Value)
        )
    )]
    access_categories => |state, parts| async move { run(&state, &parts).await }
}

/// The `access_categories` operation.
async fn run(state: &AppState, parts: &RequestParts) -> Result<Response, RestError> {
    let in_force = state.backend().categories_in_force().await?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &in_force,
    ))
}
