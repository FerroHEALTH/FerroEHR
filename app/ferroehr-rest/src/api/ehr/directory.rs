// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `DIRECTORY` (FOLDER) resource.
//!
//! Spec: `docs/specs/openehr/ITS-REST/specifications/docs/ehr/` (DIRECTORY) +
//! `specifications/operations/{directory_get_at_time,directory_update,
//! directory_create,directory_delete,directory_get_by_version_id}.yaml`.
//!
//! Every read here carries `ETag` and `Last-Modified` and no `Location`
//! (overview §"`ETag` and Last-Modified", §Location), and a `FOLDER`'s
//! `DV_MULTIMEDIA` is externalized by the same generic versioning path as a
//! COMPOSITION's, so it re-inlines on the same request.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use axum::response::Response;
use http::StatusCode;
use serde_json::Value;

use openehr_its::rest::generated::ehr::{
    DirectoryCreateParams, DirectoryDeleteParams, DirectoryGetAtTimeParams,
    DirectoryGetByVersionIdParams, DirectoryUpdateParams,
};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::{Folder, RevisionHistory};

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::response::{RawServiceResponse, ResourceMeta, ServiceResponse};

use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::RequestParts;
use crate::api::guarded_handler;
use crate::api::item_tags;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::overview::version_id::{parse_ehr_id, parse_version_uid, require_if_match};
use crate::state::AppState;

/// `directory_get_at_time` — serve the EHR's directory as of an instant.
///
/// # Errors
/// The parameter and read rejections the operation declares.
pub(crate) async fn get_at_time(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    // DIRECTORY is not templated, so it has no Simplified-Formats mapping.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let p = parts.decode(
        DirectoryGetAtTimeParams::from_request,
        DirectoryGetAtTimeParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let resp = state
        .backend()
        .get_directory_at_time_raw(ehr_id, p.version_at_time, p.path)
        .await?;
    serve_folder(&state, &parts, resp).await
}

/// Serves one directory read: a `204` for a directory deleted at the
/// addressed point (`directory_get_at_time.yaml`
/// `204_because_deleted_at_time`), otherwise the FOLDER with any requested
/// multimedia expanded and the versioning headers its metadata carries.
///
/// # Errors
/// The multimedia expansion's rejections.
async fn serve_folder(
    state: &AppState,
    parts: &RequestParts,
    resp: RawServiceResponse,
) -> Result<Response, RestError> {
    if resp.body.is_null() {
        return Ok(negotiate::body::empty(StatusCode::NO_CONTENT));
    }
    let resp = super::expand_read_if_requested(state, parts.query.as_deref(), resp).await?;
    let headers = parts.headers.clone();
    let served = state.precompressed();
    let expanded = super::expand_requested(parts.query.as_deref())?;
    super::answered(expanded, move || {
        negotiate::resource::read_raw_rm::<Folder>(
            &headers,
            resp,
            openehr_its::xml::LOCATABLE_ROOT,
            Tree::Ehr,
            served,
        )
    })
    .await
}

/// `directory_update` — commit a new version of the EHR's directory.
///
/// # Errors
/// The parameter, precondition and commit rejections the operation declares.
pub(crate) async fn update(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    // DIRECTORY is not templated, so it has no Simplified-Formats mapping.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let h = &parts.headers;
    let ok = StatusCode::OK;
    let no_content = StatusCode::NO_CONTENT;
    let base = state.config().api.base_path.clone();
    let p = parts.decode(
        DirectoryUpdateParams::from_request,
        DirectoryUpdateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let body = negotiate::decode::rm_value::<Folder>(h, &parts.body)?;
    let uv = crate::overview::committal::write_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        body,
        Some(require_if_match(&p.if_match)?),
    )?;
    // Tags are judged before the commit and written after it (see
    // `crate::api::item_tags::pending`).
    let pending_tags = item_tags::pending(h)?;
    match state.backend().update_directory(ehr_id, uv).await {
        Ok(meta) => {
            let stored_tags = item_tags::persist(
                &state,
                item_tags::TagTarget::EhrContent {
                    ehr_id,
                    target_type: "FOLDER",
                },
                &meta.uid,
                pending_tags,
            )
            .await?;
            let written =
                if negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation) {
                    Some(written_directory(&state, ehr_id, &meta).await)
                } else {
                    None
                };
            let (h, repr) = negotiate::prefer::stored(h, written);
            let repr = repr.unwrap_or_default();
            let resp = ServiceResponse::new(repr, meta);
            let mut resp = negotiate::resource::write_rm::<Folder>(
                &h,
                &base,
                no_content,
                ok,
                Some("directory"),
                &resp,
                openehr_its::xml::LOCATABLE_ROOT,
            );
            stored_tags.echo(&mut resp);
            Ok(resp)
        }
        Err(e @ ServiceError::VersionConflict(_)) => {
            let meta = state
                .backend()
                .directory_latest_meta(ehr_id)
                .await
                .ok()
                .flatten();
            Ok(negotiate::resource::error_with_meta(
                crate::overview::service_error::api_error(e),
                meta.as_ref(),
                Tree::Ehr,
            ))
        }
        Err(e) => Err(RestError::from(e)),
    }
}

/// The directory a write answers `return=representation` with: the version it
/// committed, the one its `ETag` names, whatever was written since.
///
/// # Errors
/// The read failures of the service.
async fn written_directory(
    state: &AppState,
    ehr_id: EhrId,
    meta: &ResourceMeta,
) -> Result<Value, RestError> {
    let read = state
        .backend()
        .get_directory_at_version(ehr_id, parse_version_uid(&meta.uid)?, None)
        .await?;
    super::composition::stored_body(read.body)
}

/// `directory_create` — commit the EHR's first directory version.
///
/// # Errors
/// The parameter and commit rejections the operation declares.
pub(crate) async fn create(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    // DIRECTORY is not templated, so it has no Simplified-Formats mapping.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let h = &parts.headers;
    let created = StatusCode::CREATED;
    let base = state.config().api.base_path.clone();
    let p = parts.decode(
        DirectoryCreateParams::from_request,
        DirectoryCreateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let body = negotiate::decode::rm_value::<Folder>(h, &parts.body)?;
    let uv = crate::overview::committal::write_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        body,
        None,
    )?;
    let pending_tags = item_tags::pending(h)?;
    let meta = state.backend().create_directory(ehr_id, uv).await?;
    let stored_tags = item_tags::persist(
        &state,
        item_tags::TagTarget::EhrContent {
            ehr_id,
            target_type: "FOLDER",
        },
        &meta.uid,
        pending_tags,
    )
    .await?;
    let written = if negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation) {
        Some(written_directory(&state, ehr_id, &meta).await)
    } else {
        None
    };
    let (h, repr) = negotiate::prefer::stored(h, written);
    let repr = repr.unwrap_or_default();
    let resp = ServiceResponse::new(repr, meta);
    let mut resp = negotiate::resource::write_rm::<Folder>(
        &h,
        &base,
        created,
        created,
        Some("directory"),
        &resp,
        openehr_its::xml::LOCATABLE_ROOT,
    );
    stored_tags.echo(&mut resp);
    Ok(resp)
}

/// `directory_delete` — commit a `523|deleted|` version of the EHR's
/// directory.
///
/// # Errors
/// The parameter, precondition and commit rejections the operation declares.
pub(crate) async fn delete(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    // DIRECTORY is not templated, so it has no Simplified-Formats mapping.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let h = &parts.headers;
    let p = parts.decode(
        DirectoryDeleteParams::from_request,
        DirectoryDeleteParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    // A DELETE commits a `523|deleted|` version, so the committal headers apply
    // here too (overview §"openehr-version and openehr-audit-details").
    let mut request = crate::overview::committal::delete_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        None,
    )?;
    request.preceding = Some(require_if_match(&p.if_match)?);
    match state.backend().delete_directory(ehr_id, request).await {
        // The 204 carries the new deleted version's weak `ETag` and
        // `Last-Modified` (RM common master06 §Logical Deletion).
        Ok(resp) => Ok(negotiate::resource::deleted_with_headers(&resp)),
        Err(e @ ServiceError::VersionConflict(_)) => {
            let meta = state
                .backend()
                .directory_latest_meta(ehr_id)
                .await
                .ok()
                .flatten();
            Ok(negotiate::resource::error_with_meta(
                crate::overview::service_error::api_error(e),
                meta.as_ref(),
                Tree::Ehr,
            ))
        }
        Err(e) => Err(RestError::from(e)),
    }
}

/// `directory_get_by_version_id` — serve one version of the EHR's directory.
///
/// # Errors
/// The parameter and read rejections the operation declares.
pub(crate) async fn get_by_version_id(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    // DIRECTORY is not templated, so it has no Simplified-Formats mapping.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let p = parts.decode(
        DirectoryGetByVersionIdParams::from_request,
        DirectoryGetByVersionIdParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let ovid = parse_version_uid(&p.version_uid)?;
    let resp = state
        .backend()
        .get_directory_at_version(ehr_id, ovid, p.path.as_deref())
        .await?;
    serve_folder(&state, &parts, resp).await
}

/// `versioned_directory_revision_history`, FerroEHR's own extension: the
/// `REVISION_HISTORY` of the EHR's directory, shaped as the
/// `versioned_ehr_status_revision_history` and
/// `versioned_composition_revision_history` answers are.
///
/// # Errors
/// `400` for a malformed `ehr_id`, `404` for an EHR with no directory, and
/// the read failures of the service.
pub(crate) async fn revision_history(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    // NOTE: no openEHR spec governs this route; ITS-REST 1.1.0 and its development line serve
    // no VERSIONED_FOLDER, so it is our own extension over RM common `revision_history()`.
    let raw = parts.path.get("ehr_id").ok_or_else(|| {
        RestError::from(ApiError::BadRequest(
            "missing path parameter 'ehr_id'".to_owned(),
        ))
    })?;
    let ehr_id = parse_ehr_id(raw)?;
    let resp = state.backend().directory_revision_history(ehr_id).await?;
    Ok(negotiate::resource::read_rm::<RevisionHistory>(
        &parts.headers,
        &resp,
        super::REVISION_HISTORY_ROOT_TAG,
    ))
}

/// The directory's own extension routes, mounted under the extensions root.
pub(crate) fn extension_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(versioned_directory_revision_history))
}

guarded_handler! {
    /// Read the revision history of an EHR's directory
    /// (`GET /ehr/{ehr_id}/versioned_directory/revision_history`).
    ///
    /// Our own extension: ITS-REST 1.1.0 and its development line serve the
    /// directory by version and at a time but no `VERSIONED_FOLDER`, so this
    /// route answers the RM's `revision_history()` of the EHR's directory (RM
    /// common `versioned_object.adoc`) in the shape of
    /// `versioned_ehr_status_revision_history`.
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/versioned_directory/revision_history", tag = "DIRECTORY",
        params(("ehr_id" = String, Path,
                description = "The EHR, by `EHR.ehr_id.value`.",
                example = "7d44b88c-4199-4bad-97dc-d78268e01398")),
        responses(
            (status = 200, description = "The REVISION_HISTORY of the EHR's directory, \
                                          one item per version with its commit audit, \
                                          oldest first, as the other revision histories \
                                          answer. A logically deleted directory keeps \
                                          its history, the deletion its last item.",
             body = serde_json::Value),
            (status = 400, description = "`ehr_id` is not a UUID.", body = serde_json::Value),
            (status = 401, description = "No valid credential.", body = serde_json::Value),
            (status = 403, description = "The access evaluator, the role, scope or ABAC \
                                          layer refuses the caller this EHR.",
             body = serde_json::Value),
            (status = 404, description = "The CDR holds no EHR `ehr_id`, or the EHR has \
                                          no directory.",
             body = serde_json::Value),
            (status = 406, description = "The `Accept` header names neither canonical \
                                          JSON nor canonical XML.",
             body = serde_json::Value)
        )
    )]
    versioned_directory_revision_history => revision_history
}
