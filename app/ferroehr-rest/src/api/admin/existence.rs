// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN **EHR existence check** wire: whether each of a list of EHR ids
//! names an EHR that exists, one that was deleted, or none — **our own
//! extension**.
//!
//! Every route that names an EHR answers `404` for an unknown EHR and for a
//! restricted one alike (EHDS Art. 8), so a system that keeps derived data
//! per EHR asks here, under the controller's privacy function, whether an EHR
//! it holds data for was deleted (GDPR Art. 17, Art. 19). The answer names
//! the existence, and for a deleted EHR the deletion's instant and the
//! request id its access records carry, never a restriction and never record
//! content. No access directive is read.
//!
//! Gating: the SMART route table holds the route to the
//! `__ferroehr.ehr_existence` scope, which the product scope does not reach,
//! and with `[authz.rbac]` on the caller needs the admin role, as on every
//! `/admin` route. Every call is one access record. No openEHR ITS-REST
//! operation governs this route.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the OpenAPI examples are written as JSON"
)]

use axum::response::Response;
use ferroehr::ids::EhrId;
use ferroehr::service::admin::existence::Existence;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::version_id::parse_ehr_id;
use crate::params::query_pairs;
use crate::state::AppState;

/// The operation id of the check.
pub(crate) const CHECK: &str = "admin_ehr_existence";

/// The most EHR ids one check names.
const MAX_IDS: usize = 100;

/// The existence check route — **no ITS-REST contract** (module docs).
pub(crate) fn existence_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(admin_ehr_existence))
}

/// The answer: one entry per EHR id, in the order asked.
#[derive(Debug, serde::Serialize)]
struct Answer {
    /// The entries.
    ehrs: Vec<Entry>,
}

/// What the store knows of one EHR id.
#[derive(Debug, serde::Serialize)]
struct Entry {
    /// The EHR id asked for.
    ehr_id: uuid::Uuid,
    /// `exists`, `deleted` or `unknown`.
    status: &'static str,
    /// When a deleted EHR was deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    deleted_at: Option<String>,
    /// The request id the access records of a deleted EHR's deletion carry.
    #[serde(skip_serializing_if = "Option::is_none")]
    audit_reference: Option<String>,
}

impl Entry {
    /// The entry of `ehr_id` as `existence` reads.
    fn of(ehr_id: EhrId, existence: Existence) -> Self {
        let (status, deleted_at, audit_reference) = match existence {
            Existence::Exists => ("exists", None, None),
            Existence::Deleted {
                at,
                audit_reference,
            } => ("deleted", Some(at.to_string()), audit_reference),
            Existence::Unknown => ("unknown", None, None),
        };
        Self {
            ehr_id: ehr_id.0,
            status,
            deleted_at,
            audit_reference,
        }
    }
}

guarded_handler! {
    /// Tell whether each EHR id names an EHR that exists, was deleted, or is
    /// unknown (`GET /admin/ehr-existence`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get, path = "/admin/ehr-existence", tag = "admin-existence",
        params(("ehr_id" = Vec<String>, Query,
                description = "The EHR ids to check, the parameter repeated once per id, \
                               1 to 100.")),
        responses(
            (status = 200, description = "`{ \"ehrs\": [...] }`: one entry per id in the \
                                          order asked, its `status` `exists` (whatever \
                                          the EHR's access settings), `deleted` with the \
                                          `deleted_at` instant and the `audit_reference`, \
                                          the request id of the deletion's access records, \
                                          or `unknown`. No entry names a restriction or \
                                          carries record content.",
             body = serde_json::Value,
             example = json!({ "ehrs": [
                 { "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398", "status": "exists" },
                 { "ehr_id": "0196f1f4-8c3a-7d2e-9b1a-3c5d7e9f1a2b", "status": "deleted",
                   "deleted_at": "2026-12-01T09:15:00.123456Z",
                   "audit_reference": "0196f1f4-8c3b-7a10-8f2e-4d6c8b0a2e4f" },
                 { "ehr_id": "3fa85f64-5717-4562-b3fc-2c963f66afa6", "status": "unknown" }
             ] })),
            (status = 400, description = "No `ehr_id`, more than 100, or one that is not \
                                          an EHR id.",
             body = serde_json::Value),
            (status = 401, description = "Unauthenticated.", body = serde_json::Value),
            (status = 403, description = "The token lacks the `__ferroehr.ehr_existence` \
                                          scope, or the admin role under `[authz.rbac]`.",
             body = serde_json::Value)
        )
    )]
    admin_ehr_existence as CHECK => check
}

/// The `admin_ehr_existence` operation.
pub(crate) async fn check(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let ehr_ids = ehr_ids(parts.query.as_deref())?;
    let ehrs = state
        .backend()
        .admin_ehr_existence(&ehr_ids)
        .await?
        .into_iter()
        .map(|(ehr_id, existence)| Entry::of(ehr_id, existence))
        .collect();
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &Answer { ehrs },
    ))
}

/// The repeated `ehr_id` query parameter: 1 to [`MAX_IDS`] EHR ids.
fn ehr_ids(query: Option<&str>) -> Result<Vec<EhrId>, RestError> {
    let ids = query
        .map(query_pairs)
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, _)| key == "ehr_id")
        .map(|(_, value)| parse_ehr_id(&value))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() || ids.len() > MAX_IDS {
        return Err(RestError::from(ApiError::BadRequest(format!(
            "name 1 to {MAX_IDS} EHR ids, each as an `ehr_id` parameter; got {}",
            ids.len()
        ))));
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::ehr_ids;

    const ID: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

    #[test]
    fn the_ids_are_one_to_a_hundred_ehr_ids() {
        assert_eq!(
            ehr_ids(Some(&format!("ehr_id={ID}&ehr_id={ID}")))
                .map(|ids| ids.len())
                .ok(),
            Some(2)
        );
        let many = vec![format!("ehr_id={ID}"); 101].join("&");
        for bad in [
            None,
            Some("other=1"),
            Some("ehr_id=not-an-id"),
            Some(many.as_str()),
        ] {
            assert!(ehr_ids(bad).is_err(), "{bad:?}");
        }
    }
}
