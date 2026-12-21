// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_ACCESS` reads and its replacement, **our own extension**.
//!
//! They carry an EHR's access directives over the wire, so that another
//! product can read the directives a CONTRIBUTION wrote, exchange them
//! (#5517) and replace them in one write.
//!
//! An EHR holds exactly one `EHR_ACCESS`, versioned "via the normal
//! mechanism" (RM ehr `master04-ehr_package.adoc` §EHR Access; EHR class
//! `ehr_access` 1..1), and its `settings` carry the draft
//! `ACCESS_DIRECTIVE_SETTINGS`. ITS-REST 1.1.0 publishes no `EHR_ACCESS`
//! operation, so no openEHR specification governs these routes. They are
//! mounted under the extensions root and shaped on the ITS-REST `EHR_STATUS`
//! and `VERSIONED_EHR_STATUS` operations (`docs/specs/openehr/ITS-REST/`
//! `specifications/docs/ehr/`): the same paths below the EHR, the same
//! `version_at_time` and `version_uid` addressing, the weak `ETag` and
//! `Last-Modified`. Each route runs the `EHR_STATUS` handler of its shape for
//! [`EhrAccess`]. A read that carries the `EHR_ACCESS` itself is canonical
//! JSON only, since canonical XML maps only published classes and no
//! published class defines the settings; the versioned object and its
//! revision history are canonical JSON or XML by `Accept`.
//!
//! The replacement (`PUT /ehr/{ehr_id}/ehr_access`) is shaped on the
//! ITS-REST `EHR_STATUS` update: `If-Match` names the current version, the
//! committal headers are merged into the commit, and `Prefer` chooses the
//! answer. It commits the one-version CONTRIBUTION the contribution route
//! would, with the committer the server writes for the caller, so both
//! writes meet one `EHR_ACCESS` writer gate and give one set of refusals.

use axum::response::Response;
use ferroehr::error::ServiceError;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::response::ServiceResponse;
use http::StatusCode;
use openehr_its::rest::generated::ehr::EhrStatusUpdateParams;
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::EhrAccess;
use serde_json::Value;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::RequestParts;
use crate::api::guarded_handler;
use crate::api::refusals::{ResponseMap, SpecProfileConflict, json_responses};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::overview::negotiate::{WireFormat, content_type_format};
use crate::overview::version_id::{parse_ehr_id, require_if_match};
use crate::state::AppState;

/// The `EHR_ACCESS` routes, mounted beside the openEHR base path.
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(ehr_access_get_at_time, ehr_access_update))
        .routes(routes!(ehr_access_get_by_version_id))
        .routes(routes!(versioned_ehr_access_get))
        .routes(routes!(versioned_ehr_access_revision_history))
        .routes(routes!(versioned_ehr_access_version_get_at_time))
        .routes(routes!(versioned_ehr_access_version_get_by_id))
}

/// The answers every `EHR_ACCESS` read can give besides its `200`, as one
/// response map for the OpenAPI document.
struct EhrAccessRefusal;

impl utoipa::IntoResponses for EhrAccessRefusal {
    fn responses() -> ResponseMap {
        json_responses(&[
            (
                400,
                "`ehr_id` is not a UUID, `version_uid` is not an OBJECT_VERSION_ID, or \
                 `version_at_time` is not an extended ISO 8601 date-time.",
            ),
            (401, "No valid credential."),
            (
                403,
                "The access evaluator refuses the caller this EHR, naming its \
                 `refused-*` code, or the role, scope or ABAC layer refuses the read.",
            ),
            (
                404,
                "No such EHR, an EHR an EHDS restriction or opt-out hides from the \
                 caller, or no EHR_ACCESS version at the addressed version or instant.",
            ),
            (
                406,
                "The `Accept` header cannot be satisfied: EHR_ACCESS is not templated, \
                 so no Simplified Format serves it, and a read that carries the \
                 EHR_ACCESS is `application/json` only, since no canonical-XML class \
                 maps its settings.",
            ),
        ])
    }
}

guarded_handler! {
    /// Read the `EHR_ACCESS` of an EHR, current or at a point in time
    /// (`GET /ehr/{ehr_id}/ehr_access`). **Our own extension** (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/ehr_access", tag = "EHR_ACCESS",
        params(
            ("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`."),
            ("version_at_time" = Option<String>, Query,
             description = "An extended ISO 8601 date-time: the version extant then. \
                            Absent reads the current version.")
        ),
        responses(
            (status = 200, description = "The bare EHR_ACCESS with its `uid`, its \
                                          `settings` the `ACCESS_DIRECTIVE_SETTINGS` of \
                                          the EHR's directives, as canonical JSON. \
                                          `ETag` is the weak `W/\"<version_uid>\"` of \
                                          the version served and `Last-Modified` its \
                                          commit instant.",
             headers(("redacted" = String, description = "`marking` when the \
                      caller is a gate-keeper who is not the subject, who reads the \
                      settings without their marking and a version without its \
                      `signature`.")),
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    ehr_access_get_at_time => super::ehr_status::get_at_time::<EhrAccess>
}

guarded_handler! {
    /// Read the `EHR_ACCESS` of an EHR at a version
    /// (`GET /ehr/{ehr_id}/ehr_access/{version_uid}`). **Our own extension**
    /// (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/ehr_access/{version_uid}", tag = "EHR_ACCESS",
        params(
            ("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`."),
            ("version_uid" = String, Path,
             description = "The version, its full `object_id::creating_system_id::\
                            version_tree_id`; one naming another system is `404`.")
        ),
        responses(
            (status = 200, description = "The bare EHR_ACCESS of that version, its \
                                          weak `ETag` and its `Last-Modified`.",
             headers(("redacted" = String, description = "`marking` when the \
                      caller is a gate-keeper who is not the subject, who reads the \
                      settings without their marking and a version without its \
                      `signature`.")),
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    ehr_access_get_by_version_id => super::ehr_status::get_by_version_id::<EhrAccess>
}

guarded_handler! {
    /// Read the `VERSIONED_EHR_ACCESS` of an EHR
    /// (`GET /ehr/{ehr_id}/versioned_ehr_access`). **Our own extension**
    /// (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/versioned_ehr_access", tag = "EHR_ACCESS",
        params(("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`.")),
        responses(
            (status = 200, description = "The VERSIONED_EHR_ACCESS: its uid, `owner_id` \
                                          and `time_created`. `ETag` is the weak \
                                          `W/\"<versioned_object_uid>\"` and \
                                          `Last-Modified` the commit instant of its \
                                          newest version.",
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    versioned_ehr_access_get => super::versioned_ehr_status::get::<EhrAccess>
}

guarded_handler! {
    /// Read the revision history of an EHR's `EHR_ACCESS`
    /// (`GET /ehr/{ehr_id}/versioned_ehr_access/revision_history`). **Our own
    /// extension** (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/versioned_ehr_access/revision_history", tag = "EHR_ACCESS",
        params(("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`.")),
        responses(
            (status = 200, description = "The REVISION_HISTORY of the EHR_ACCESS, one \
                                          item per version with its commit audit.",
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    versioned_ehr_access_revision_history =>
        super::versioned_ehr_status::revision_history::<EhrAccess>
}

guarded_handler! {
    /// Read the VERSION of an EHR's `EHR_ACCESS` extant at a point in time
    /// (`GET /ehr/{ehr_id}/versioned_ehr_access/version`). **Our own
    /// extension** (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/versioned_ehr_access/version", tag = "EHR_ACCESS",
        params(
            ("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`."),
            ("version_at_time" = Option<String>, Query,
             description = "An extended ISO 8601 date-time: the version extant then. \
                            Absent reads the newest version.")
        ),
        responses(
            (status = 200, description = "The ORIGINAL_VERSION or IMPORTED_VERSION \
                                          wrapping the EHR_ACCESS, with its commit \
                                          audit, its weak `ETag` and its \
                                          `Last-Modified`.",
             headers(("redacted" = String, description = "`marking` when the \
                      caller is a gate-keeper who is not the subject, who reads the \
                      settings without their marking and a version without its \
                      `signature`.")),
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    versioned_ehr_access_version_get_at_time =>
        super::versioned_ehr_status::version_get_at_time::<EhrAccess>
}

guarded_handler! {
    /// Read one VERSION of an EHR's `EHR_ACCESS`
    /// (`GET /ehr/{ehr_id}/versioned_ehr_access/version/{version_uid}`).
    /// **Our own extension** (module docs).
    #[utoipa::path(
        get, path = "/ehr/{ehr_id}/versioned_ehr_access/version/{version_uid}",
        tag = "EHR_ACCESS",
        params(
            ("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`."),
            ("version_uid" = String, Path,
             description = "The version, its full `object_id::creating_system_id::\
                            version_tree_id`.")
        ),
        responses(
            (status = 200, description = "The ORIGINAL_VERSION or IMPORTED_VERSION of \
                                          that uid, with its weak `ETag` and its \
                                          `Last-Modified`.",
             headers(("redacted" = String, description = "`marking` when the \
                      caller is a gate-keeper who is not the subject, who reads the \
                      settings without their marking and a version without its \
                      `signature`.")),
             body = serde_json::Value),
            EhrAccessRefusal,
            SpecProfileConflict
        )
    )]
    versioned_ehr_access_version_get_by_id =>
        super::versioned_ehr_status::version_get_by_id::<EhrAccess>
}

/// The answers the `EHR_ACCESS` replacement can give besides its `200` and
/// `204`, as one response map for the OpenAPI document.
struct EhrAccessWriteRefusal;

impl utoipa::IntoResponses for EhrAccessWriteRefusal {
    fn responses() -> ResponseMap {
        json_responses(&[
            (
                400,
                "`ehr_id` is not a UUID, `If-Match` is absent or not a version uid, or \
                 the body is not an EHR_ACCESS.",
            ),
            (401, "No valid credential."),
            (
                403,
                "The caller is neither an administrator nor a gate-keeper of the \
                 current settings, changes the controller's marking or exclusions, \
                 states a committer who is not the caller, or the role, scope or ABAC \
                 layer refuses the write.",
            ),
            (
                404,
                "No such EHR, an EHR an EHDS restriction or opt-out hides from the \
                 caller, or an EHR with no EHR_ACCESS.",
            ),
            (
                406,
                "The `Accept` header wins canonical XML, which no class maps the \
                 settings to.",
            ),
            (
                412,
                "`If-Match` does not name the current EHR_ACCESS version. The answer \
                 carries the current version's `ETag` and `Last-Modified`.",
            ),
            (
                415,
                "The `Content-Type` is not `application/json`: a Simplified Format, or \
                 canonical XML, which no class maps the settings from.",
            ),
            (
                422,
                "The body parses and breaks the reference model or the access \
                 settings' rules.",
            ),
        ])
    }
}

guarded_handler! {
    /// Replace the `EHR_ACCESS` of an EHR (`PUT /ehr/{ehr_id}/ehr_access`).
    /// **Our own extension** (module docs).
    #[utoipa::path(
        put, path = "/ehr/{ehr_id}/ehr_access", tag = "EHR_ACCESS",
        params(
            ("ehr_id" = String, Path, description = "The EHR, by `EHR.ehr_id.value`."),
            ("If-Match" = String, Header,
             description = "The current EHR_ACCESS version uid, double-quoted, or the \
                            weak `W/\"…\"` form the reads emit. It becomes the new \
                            version's `preceding_version_uid`."),
            ("Prefer" = Option<String>, Header,
             description = "`return=minimal` (the default, `204`), \
                            `return=identifier` (`200` with `{\"uid\"}`) or \
                            `return=representation` (`200` with the EHR_ACCESS)."),
            ("openehr-version" = Option<String>, Header,
             description = "Committal metadata for the new version, as on the \
                            ITS-REST `EHR_STATUS` update."),
            ("openehr-audit-details" = Option<String>, Header,
             description = "Committal AUDIT_DETAILS, as on the ITS-REST `EHR_STATUS` \
                            update. `change_type` defaults to `251|modification|`; \
                            a stated committer who is not the caller is `403`.")
        ),
        request_body(content = serde_json::Value, content_type = "application/json",
                     description = "The whole EHR_ACCESS, its `settings` the \
                                    `ACCESS_DIRECTIVE_SETTINGS` of the EHR's \
                                    directives."),
        responses(
            (status = 200, description = "Replaced, with the identifier or the \
                                          EHR_ACCESS the `Prefer` header asked for. \
                                          `ETag`, `Last-Modified` and `Location` name \
                                          the new version.",
             body = serde_json::Value),
            (status = 204, description = "Replaced. `ETag`, `Last-Modified` and \
                                          `Location` name the new version."),
            EhrAccessWriteRefusal,
            SpecProfileConflict
        )
    )]
    ehr_access_update => update
}

/// The `ehr_access_update` operation.
async fn update(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    // NOTE: our own design, EHR_ACCESS is an extension, so its `Location` names the
    // extensions root, as PARTY_RELATIONSHIP's does (#4330).
    let base = state.config().api.extensions_path();
    crate::formats::dispatch::guard_non_templated(h)?;
    super::refuse_unmapped_xml::<EhrAccess>(h)?;
    if content_type_format(h) != Some(WireFormat::CanonicalJson) {
        return Err(RestError::from(ApiError::UnsupportedMediaType(
            "the EHR_ACCESS settings are of a scheme no canonical-XML class maps, so this \
             operation accepts application/json only"
                .to_owned(),
        )));
    }
    let p = parts.decode(
        EhrStatusUpdateParams::from_request,
        EhrStatusUpdateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let body = negotiate::decode::rm_value::<EhrAccess>(h, &parts.body)?;
    let committer =
        ferroehr::versioning::committer::request_committer(state.config().api.system_id());
    let request = crate::overview::committal::write_request(
        h,
        committer.clone(),
        body,
        Some(require_if_match(&p.if_match)?),
    )?;
    match state
        .backend()
        .replace_ehr_access(ehr_id, request, committer)
        .await
    {
        Ok(meta) => {
            let repr =
                if negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation) {
                    state
                        .backend()
                        .ehr_object(ehr_id, EhrObject::Access, None)
                        .await?
                        .body
                } else {
                    Value::Null
                };
            Ok(negotiate::resource::write_rm::<EhrAccess>(
                h,
                &base,
                StatusCode::NO_CONTENT,
                StatusCode::OK,
                Some("ehr_access"),
                &ServiceResponse::new(repr, meta),
                openehr_its::xml::LOCATABLE_ROOT,
            ))
        }
        Err(e @ ServiceError::VersionConflict(_)) => {
            let meta = state
                .backend()
                .ehr_object_latest_meta(ehr_id, EhrObject::Access)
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
