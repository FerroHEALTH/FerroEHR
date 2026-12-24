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
use ferroehr::service::ehr::access_coverage::{CategoriesView, CategoryEntry};
use ferroehr::system_log::categories::MapSource;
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

/// The category map in force, beside the templates this store holds.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
struct CategoriesInForce {
    /// The version of the `audit-categories` register; `0` is the default.
    version: i64,
    /// Whose entries apply.
    source: CategorySource,
    /// Every priority category of EHDS Art. 14(1) and every national one the
    /// deployment declares, one that holds nothing included.
    categories: Vec<MappedCategory>,
    /// The stored templates no entry names, by their id or by their root
    /// archetype: no category covers their compositions.
    unmapped_templates: Vec<String>,
}

/// Whose entries the category map in force holds: the deployment's own
/// (`declared`), the ones FerroEHR ships (`shipped`), or none (`none`).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
enum CategorySource {
    /// The deployment's own.
    Declared,
    /// The ones FerroEHR ships.
    Shipped,
    /// None apply.
    None,
}

/// One category of data, with what holds its data.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
struct MappedCategory {
    /// The code system of the category.
    system: String,
    /// The code of the category.
    code: String,
    /// The templates the map puts in the category, in lower case.
    templates: Vec<String>,
    /// The root archetypes the map puts in the category, in lower case, read
    /// for a composition whose template the map does not name.
    archetypes: Vec<String>,
    /// The stored templates whose compositions are of the category.
    stored_templates: Vec<String>,
}

impl From<CategoriesView> for CategoriesInForce {
    fn from(view: CategoriesView) -> Self {
        Self {
            version: view.version,
            source: view.source.into(),
            categories: view
                .categories
                .into_iter()
                .map(MappedCategory::from)
                .collect(),
            unmapped_templates: view.unmapped_templates,
        }
    }
}

impl From<MapSource> for CategorySource {
    fn from(source: MapSource) -> Self {
        match source {
            MapSource::Declared => Self::Declared,
            MapSource::Shipped => Self::Shipped,
            MapSource::None => Self::None,
        }
    }
}

impl From<CategoryEntry> for MappedCategory {
    fn from(entry: CategoryEntry) -> Self {
        Self {
            system: entry.system,
            code: entry.code,
            templates: entry.templates,
            archetypes: entry.archetypes,
            stored_templates: entry.stored_templates,
        }
    }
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
            (status = 200, description = "The category map in force: each category with the \
                                          templates and root archetypes that hold its \
                                          data and the stored templates it covers, and \
                                          the stored templates no entry names.",
             body = CategoriesInForce),
            (status = 401, description = "No valid credential.", body = serde_json::Value)
        )
    )]
    access_categories => |state, parts| async move { run(&state, &parts).await }
}

/// The `access_categories` operation.
async fn run(state: &AppState, parts: &RequestParts) -> Result<Response, RestError> {
    let in_force = CategoriesInForce::from(state.backend().categories_in_force().await?);
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &in_force,
    ))
}
