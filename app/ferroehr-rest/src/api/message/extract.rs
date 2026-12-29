// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! EHR-Extract export and import over the MESSAGE extension wire — **our own
//! extension** (see [`super`] for the whole group's spec-silence flag).
//!
//! Both exports answer `200` with one canonical `EXTRACT`, holding one
//! `EXTRACT_ENTITY_CHAPTER` per exported EHR (RM `ehr_extract` `master04` §The
//! Manifest), the one form both imports read. `import_ehr`
//! creates an EHR and answers `201` naming it; `import_ehr_extract` adds
//! versions to an existing one and answers `204`.
//!
//! NOTE (no openEHR spec governs role semantics on an unspecified route — our
//! own design/extension): the shared authentication + RBAC layer answers before
//! any handler runs, so every route carries `401` and every route the coarse
//! gate classifies as a WRITE carries `403` for the configured read-only role.
//! `POST /message/export` is not one: `export_ehr_extracts` commits nothing,
//! so it is pinned as a read
//! (`ferroehr-rest::extensions::access::authz::EXTENSION_READ_ROUTES`), like the
//! released ad-hoc AQL `POST`; the import routes stay writes.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use axum::response::Response;
use http::StatusCode;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use serde_json::json;

use openehr_its::rest::runtime::ApiError;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::ehr_extract::common::extract_spec::ExtractSpec;

use ferroehr::ids::EhrId;
use ferroehr::service::message::import_check::CompositionOutcome;
use ferroehr::service::message::received::Received;

use crate::api::refusals::NoCredential;
use crate::api::{RequestParts, guarded_handler};
use crate::extensions::access::ehr_access;
use crate::extensions::access::pep::CredentialScope;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::params;
use crate::state::AppState;

/// The EHR-Extract extension routes as a native `utoipa-axum` router — **no
/// ITS-REST contract** (see the module docs). Group-relative paths (nested
/// under the extensions root); every operation runs through [`guarded_dispatch`](crate::api::guarded_dispatch) onto
/// its handler.
pub(crate) fn extract_routes() -> OpenApiRouter<AppState> {
    // One `routes!` per PATH (handlers in a single call must share the path).
    OpenApiRouter::new()
        .routes(routes!(message_export_ehrs))
        .routes(routes!(message_export_ehr_extracts))
        .routes(routes!(message_import_ehr))
        .routes(routes!(message_import_ehr_extract))
        .routes(routes!(message_import_check))
}

guarded_handler! {
    /// Export one whole EHR as one EXTRACT (`GET /message/export/{ehr_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs).
    #[utoipa::path(
        get, path = "/message/export/{ehr_id}", tag = "message",
        params(("ehr_id" = String, Path, description = "The EHR to export.")),
        responses(
            (status = 200, description = "One canonical `EXTRACT` whose one \
                                          `EXTRACT_ENTITY_CHAPTER`, keyed by the \
                                          EHR id, carries every versioned object \
                                          of the EHR, latest versions only \
                                          (`extract_version_spec.adoc`: \"By \
                                          default, only latest versions are \
                                          included\"). A party the content refers \
                                          to is in a demographics chapter, and is \
                                          an item with `is_masked` true for a \
                                          caller who may not read the DEMOGRAPHIC \
                                          API.",
             body = serde_json::Value),
            (status = 400, description = "`ehr_id` is not a well-formed UUID. \
                                          Refused before \
                                          any lookup: a malformed identifier is \
                                          never resolved against the store.",
             body = serde_json::Value),
            NoCredential,
            (status = 404, description = "No EHR with this id.",
             body = serde_json::Value),
            (status = 406, description = "No representation satisfies `Accept` \
                                          (the extract list is JSON only).",
             body = serde_json::Value)
        )
    )]
    message_export_ehrs => export_ehrs
}

guarded_handler! {
    /// Export one EXTRACT by `EXTRACT_SPEC` (`POST /message/export`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). A read modelled as `POST`
    /// because its selector is a whole `EXTRACT_SPEC` structure, exactly as the
    /// released ad-hoc AQL read is (`query_execute_post`).
    #[utoipa::path(
        post, path = "/message/export", tag = "message",
        request_body(content = serde_json::Value,
                     description = "A canonical `EXTRACT_SPEC` (RM `ehr_extract` \
                                    `extract_spec.adoc`): the mandatory `manifest` \
                                    naming the entities (each by `ehr_id` or \
                                    `subject_id`, optionally narrowed by \
                                    `item_list`), the `extract_type` coded term, \
                                    and the optional `version_spec`.",
                     example = json!({
                         "_type": "EXTRACT_SPEC",
                         "extract_type": {
                             "_type": "DV_CODED_TEXT",
                             "value": "openEHR EHR",
                             "defining_code": {
                                 "_type": "CODE_PHRASE",
                                 "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                                 "code_string": "803"
                             }
                         },
                         "include_multimedia": false,
                         "priority": 0,
                         "link_depth": 0,
                         "manifest": {
                             "_type": "EXTRACT_MANIFEST",
                             "entities": [ {
                                 "_type": "EXTRACT_ENTITY_MANIFEST",
                                 "extract_id_key": "7d44b88c-4199-4bad-97dc-d78268e01398",
                                 "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398"
                             } ]
                         }
                     })),
        responses(
            (status = 200, description = "One canonical `EXTRACT` holding one \
                                          `EXTRACT_ENTITY_CHAPTER` per manifest \
                                          entity, in manifest order, keyed by its \
                                          `extract_id_key`, and one demographics \
                                          chapter for the parties the content \
                                          references (RM `ehr_extract` `master04` \
                                          §The Manifest). A caller who may not read \
                                          the DEMOGRAPHIC API gets an item with \
                                          `is_masked` true for each of them.",
             body = serde_json::Value),
            (status = 400, description = "The body is not a well-formed \
                                          `EXTRACT_SPEC`, an entity names neither \
                                          `ehr_id` nor `subject_id`, a \
                                          `subject_id` more than one EHR names, \
                                          each in a namespace of its own, an \
                                          `extract_type` outside the \
                                          extract-content-type codes RM ehr_extract \
                                          `master04-common_package.adoc` names \
                                          (`openehr-ehr`, `openehr-demographic`, \
                                          `openehr-synchronisation`, \
                                          `openehr-generic`, `generic-emr`, plus \
                                          the catch-all `other`), or a \
                                          selection this service does not support \
                                          (`criteria`, an unsupported \
                                          `commit_time_interval`).",
             body = serde_json::Value),
            NoCredential,
            (status = 403, description = "The `EHR_ACCESS` settings of an EHR the \
                                          manifest names refuse the caller. Every \
                                          named EHR passes the gate a read of it \
                                          passes before any content is read, so \
                                          one refused EHR refuses the whole \
                                          export.",
             body = serde_json::Value),
            (status = 404, description = "An entity's `ehr_id`/`subject_id` \
                                          resolves to no EHR, or an \
                                          `item_list` entry names no version \
                                          container in that EHR.",
             body = serde_json::Value),
            (status = 415, description = "The request `Content-Type` is neither \
                                          `application/json` nor `application/xml`.",
             body = serde_json::Value),
            (status = 500, description = "The `EHR_ACCESS` settings of an EHR the \
                                          manifest names cannot be read, so the \
                                          EHR is held closed and the export is \
                                          refused.",
             body = serde_json::Value)
        )
    )]
    message_export_ehr_extracts => export_ehr_extracts
}

guarded_handler! {
    /// Import a whole EHR from an EXTRACT (`POST /message/import{?ehr_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). The target EHR id is optional — hence a query parameter rather than a path
    /// segment: the resource being created is the EHR, and the caller MAY fix its
    /// identifier (RM common `master06` §Copying Case 1).
    #[utoipa::path(
        post, path = "/message/import", tag = "message",
        params(("ehr_id" = Option<String>, Query,
                description = "Optional: create the clone under THIS identifier \
                               (the same patient in another EHR system). \
                               Absent ⇒ the source EHR id the extract \
                               carries is re-used (RM common `master06` §Copying \
                               Case 1).")),
        request_body(content = serde_json::Value,
                     description = "A canonical `EXTRACT` (RM `ehr_extract` \
                                    `extract.adoc`) carrying the whole EHR: it \
                                    MUST include an `EHR_STATUS` versioned object, \
                                    since `EHR.ehr_status` is `1..1`.",
                     example = json!({ "_type": "EXTRACT" })),
        responses(
            (status = 201, description = "The EHR was cloned. The body names the \
                                          created EHR (`{ \"uid\": … }`), which a \
                                          caller that supplied no `ehr_id` cannot \
                                          otherwise know.",
             headers(
                 ("ferroehr-notices" = String,
                  description = "OUR EXTENSION (no openEHR spec governs it): what no \
                                 template checked, as `template-missing=<count>` for \
                                 the COMPOSITION versions whose operational template \
                                 this server does not hold, `template-refused=<count>` \
                                 for those a commit would refuse, and \
                                 `not-checked=<count>` for the codes nobody could \
                                 check. They are stored as the source committed them \
                                 (RM common `master06` §Copying), and each version \
                                 lists its own at \
                                 `/ehr/{ehr_id}/composition/{version_uid}/notices`. A \
                                 kind with none is left out; absent when there is \
                                 none at all.")
             ),
             body = serde_json::Value,
             example = json!({ "uid": "7d44b88c-4199-4bad-97dc-d78268e01398" })),
            (status = 400, description = "The body is not a well-formed `EXTRACT`, \
                                          it carries no `EHR_STATUS` versioned \
                                          object, it names no source EHR id while \
                                          `ehr_id` is absent, or a content item / \
                                          `ORIGINAL_VERSION` is malformed.",
             body = serde_json::Value),
            NoCredential,
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: an import \
                                          writes, so it is refused before the body \
                                          is read. Or the extract carries parties \
                                          and the caller may not write the \
                                          DEMOGRAPHIC API, or one of them there.",
             body = serde_json::Value),
            (status = 409, description = "An EHR with the target id already \
                                          exists, or the imported \
                                          `EHR_STATUS` names a subject another EHR \
                                          already holds (one EHR per subject, RM \
                                          ehr `master04` §EHR Status).",
             body = serde_json::Value),
            (status = 415, description = "The request `Content-Type` is neither \
                                          `application/json` nor `application/xml`.",
             body = serde_json::Value)
        )
    )]
    message_import_ehr => import_ehr
}

guarded_handler! {
    /// Import an EXTRACT into an existing EHR
    /// (`POST /message/import/{ehr_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). RM common `master06` §Copying Cases 2/3 describe the copy.
    #[utoipa::path(
        post, path = "/message/import/{ehr_id}", tag = "message",
        params(("ehr_id" = String, Path,
                description = "The EHR the extract's content lands in \
                               (mandatory).")),
        request_body(content = serde_json::Value,
                     description = "A canonical `EXTRACT` whose content items \
                                    become new versions of the addressed EHR's \
                                    versioned objects.",
                     example = json!({ "_type": "EXTRACT" })),
        responses(
            (status = 204, description = "The extract's versions landed. No body: \
                                          the operation returns nothing, and \
                                          the affected resources are read through \
                                          their own released endpoints.",
             headers(
                 ("ferroehr-notices" = String,
                  description = "OUR EXTENSION (no openEHR spec governs it): what no \
                                 template checked, as `template-missing=<count>` for \
                                 the COMPOSITION versions whose operational template \
                                 this server does not hold, `template-refused=<count>` \
                                 for those a commit would refuse, and \
                                 `not-checked=<count>` for the codes nobody could \
                                 check. They are stored as the source committed them \
                                 (RM common `master06` §Copying), and each version \
                                 lists its own at \
                                 `/ehr/{ehr_id}/composition/{version_uid}/notices`. A \
                                 kind with none is left out; absent when there is \
                                 none at all.")
             )),
            (status = 400, description = "The body is not a well-formed `EXTRACT`, \
                                          `ehr_id` is not a well-formed UUID, or a \
                                          content item / `ORIGINAL_VERSION` is \
                                          malformed.",
             body = serde_json::Value),
            NoCredential,
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: an import \
                                          writes, so it is refused before the body \
                                          is read. Or the caller's scopes do not \
                                          cover what the extract does to the EHR \
                                          (`c` for a new object, `u` for a version \
                                          of one it holds, `d` for a deletion), or \
                                          it carries parties and the caller may \
                                          not write the DEMOGRAPHIC API, or one of \
                                          them there. Or a commit of one of the \
                                          versions into the EHR would be refused: \
                                          the settings of the EHR or a rule of \
                                          the access policy refuse the caller, or \
                                          the EHR or the object is under a \
                                          restriction of processing.",
             body = serde_json::Value),
            (status = 404, description = "No EHR with this id, or none the caller may \
                                          know of, or the extract brings a version \
                                          of an object the caller may not see.",
             body = serde_json::Value),
            (status = 409, description = "The EHR already holds an \
                                          `EHR_STATUS`/`EHR_ACCESS` under a \
                                          different object id, or the imported \
                                          status names a subject another EHR \
                                          holds, or the EHR is not modifiable and \
                                          the extract writes content without an \
                                          `EHR_STATUS` that makes it so.",
             body = serde_json::Value),
            (status = 415, description = "The request `Content-Type` is neither \
                                          `application/json` nor `application/xml`.",
             body = serde_json::Value),
            (status = 422, description = "A version in the extract is semantically \
                                          invalid (template/RM/terminology \
                                          validation).",
             body = serde_json::Value)
        )
    )]
    message_import_ehr_extract => import_ehr_extract
}

guarded_handler! {
    /// Check an EXTRACT before it is imported (`POST /message/import-check`).
    ///
    /// **Our own extension, no ITS-REST operation governs this** (module
    /// docs). It runs `import_ehr` as far as its admission and validates every
    /// composition version against its operational template, and writes
    /// nothing: the import replays each `ORIGINAL_VERSION` unchanged (RM common
    /// `master06` §Copying) without re-validating it (#2988, #7791).
    #[utoipa::path(
        post, path = "/message/import-check", tag = "message",
        params(("ehr_id" = Option<String>, Query,
                description = "Optional: the EHR id the import would create, as \
                               `POST /message/import` takes it.")),
        request_body(content = serde_json::Value,
                     description = "The canonical `EXTRACT` the import would read.",
                     example = json!({ "_type": "EXTRACT" })),
        responses(
            (status = 200, description = "What the import would find. `ehr_id` is \
                                          the EHR it would create, when known; \
                                          `refusal` is the status and message the \
                                          import would answer, or null when it \
                                          would pass; `compositions` holds one \
                                          entry per composition version, with its \
                                          `version_uid`, its `template_id` and its \
                                          `outcome` (`valid`, `template_missing`, \
                                          `invalid` with its `violations`, or \
                                          `no_data`).",
             body = serde_json::Value,
             example = json!({
                 "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                 "refusal": null,
                 "compositions": [{
                     "version_uid": "8849182c-82ad-4088-a07f-48ead4180515::source.example::1",
                     "template_id": "vital_signs.v1",
                     "outcome": "valid",
                     "violations": []
                 }]
             })),
            (status = 400, description = "`ehr_id` is not a well-formed UUID, or \
                                          the body does not decode as an \
                                          `EXTRACT`.",
             body = serde_json::Value),
            NoCredential,
            (status = 403, description = "The caller may not import, so the check \
                                          tells it nothing.",
             body = serde_json::Value),
            (status = 415, description = "The request `Content-Type` is neither \
                                          `application/json` nor `application/xml`.",
             body = serde_json::Value)
        )
    )]
    message_import_check => check_import
}

// ── operations ────────────────────────────────────────────────────────────────

/// The `message_export_ehrs` operation.
pub(crate) async fn export_ehrs(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let ehr_id = super::path_ehr_id(&parts)?;
    let scope = CredentialScope::current(&state);
    let extract = state.backend().export_ehr(ehr_id, &scope).await?;
    let mut resp = negotiate::body::respond(h, StatusCode::OK, &extract);
    mark_redacted(&state, &mut resp, &extract, &[ehr_id]).await?;
    Ok(resp)
}

/// The `message_export_ehr_extracts` operation.
pub(crate) async fn export_ehr_extracts(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let spec = negotiate::decode::rm_value::<ExtractSpec>(h, &parts.body)?;
    let ehr_ids = state.backend().manifest_ehr_ids(&spec).await?;
    if let Err(refusal) =
        ehr_access::enforce_each(&state, "message_export_ehr_extracts", &ehr_ids).await
    {
        return Ok(*refusal);
    }
    let scope = CredentialScope::current(&state);
    let extract = state.backend().export_ehr_extracts(spec, &scope).await?;
    let mut resp = negotiate::body::respond(h, StatusCode::OK, &extract);
    mark_redacted(&state, &mut resp, &extract, &ehr_ids).await?;
    Ok(resp)
}

/// Says in a response header that `extract`, read from `ehr_ids`, carries an
/// `EHR_ACCESS` version without its marking and signature
/// (`FerroEhrService::extract_redacts`); our own design (#6165).
async fn mark_redacted(
    state: &AppState,
    resp: &mut Response,
    extract: &serde_json::Value,
    ehr_ids: &[EhrId],
) -> Result<(), RestError> {
    let carries = extract
        .get("chapters")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|chapter| chapter.get("items")?.as_array())
        .flatten()
        .any(|item| {
            item.pointer("/item/_type")
                .and_then(serde_json::Value::as_str)
                == Some("X_VERSIONED_EHR_ACCESS")
                && item
                    .pointer("/item/versions")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|versions| !versions.is_empty())
        });
    if !carries {
        return Ok(());
    }
    for ehr_id in ehr_ids {
        if state.backend().extract_redacts(*ehr_id).await? {
            negotiate::resource::set_redacted(resp);
            break;
        }
    }
    Ok(())
}

/// The `message_import_ehr` operation.
pub(crate) async fn import_ehr(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let requested = query_ehr_id(&parts)?;
    let extract = read_extract(&parts)?;
    let scope = CredentialScope::current(&state);
    let imported = state.backend().import_ehr(requested, extract, &scope).await;
    let created = match scope.judged(imported)? {
        Ok(created) => created,
        Err(refusal) => return Ok(refusal),
    };
    let mut resp =
        negotiate::prefer::identifier_response(h, StatusCode::CREATED, &created.ehr_id.to_string());
    negotiate::notices::set_import_notices(&mut resp, created.notices);
    Ok(resp)
}

/// The `message_import_ehr_extract` operation.
pub(crate) async fn import_ehr_extract(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let ehr_id = super::path_ehr_id(&parts)?;
    let extract = read_extract(&parts)?;
    let scope = CredentialScope::current(&state);
    let import = state.backend().import_ehr_extract(ehr_id, extract, &scope);
    let notices = match scope.judged(import.await)? {
        Ok(notices) => notices,
        Err(refusal) => return Ok(refusal),
    };
    let mut resp = negotiate::body::empty(StatusCode::NO_CONTENT);
    negotiate::notices::set_import_notices(&mut resp, notices);
    Ok(resp)
}

/// The `message_import_check` operation.
pub(crate) async fn check_import(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let requested = query_ehr_id(&parts)?;
    let extract = read_extract(&parts)?;
    let scope = CredentialScope::current(&state);
    let checked = state
        .backend()
        .check_import(requested, extract, &scope)
        .await;
    let check = match scope.judged(checked)? {
        Ok(check) => check,
        Err(refusal) => return Ok(refusal),
    };
    let compositions: Vec<serde_json::Value> = check
        .compositions
        .iter()
        .map(|found| {
            let (outcome, violations) = match &found.outcome {
                CompositionOutcome::Valid => ("valid", &[][..]),
                CompositionOutcome::TemplateMissing => ("template_missing", &[][..]),
                CompositionOutcome::Invalid(violations) => ("invalid", violations.as_slice()),
                CompositionOutcome::NoData => ("no_data", &[][..]),
            };
            json!({
                "version_uid": found.version_uid,
                "template_id": found.template_id,
                "outcome": outcome,
                "violations": violations
                    .iter()
                    .map(|v| json!({ "path": v.path, "message": v.message }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let refusal = check.refusal.map(|refused| {
        let refused = RestError::from(refused);
        json!({
            "status": refused.status().as_u16(),
            "message": crate::overview::error::detail_of(refused.error()),
        })
    });
    let body = json!({
        "ehr_id": check.ehr_id.map(|id| id.to_string()),
        "refusal": refusal,
        "compositions": compositions,
    });
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &body,
    ))
}

/// Decode the request body as a canonical `EXTRACT` (JSON or XML, per the
/// shared RM body negotiation).
///
/// One whose COMPOSITIONs are of the released RM generation is read too
/// ([`Received`]).
fn read_extract(parts: &RequestParts) -> Result<Received, RestError> {
    let (h, body) = (&parts.headers, &parts.body);
    let refused = match negotiate::decode::rm_value::<Extract>(h, body) {
        Ok(extract) => return Ok(extract.into()),
        Err(refused) => refused,
    };
    let received =
        if negotiate::content_type_format(h) == Some(negotiate::WireFormat::CanonicalJson) {
            let read = negotiate::decode::refuse_repeated_names(body)
                .and_then(|()| negotiate::decode::json_value(h, body));
            match read {
                Ok(value) => value,
                Err(_) => return Err(refused.into()),
            }
        } else {
            let released = negotiate::decode::rm_value::<
                openehr_rm::v1_1::ehr_extract::common::extract::Extract,
            >(h, body);
            match released {
                Ok(released) => openehr_its::json::to_canonical_value(&released),
                Err(_) => return Err(refused.into()),
            }
        };
    Received::with_released(received).ok_or_else(|| refused.into())
}

/// The OPTIONAL `ehr_id` query parameter of `import_ehr`.
fn query_ehr_id(parts: &RequestParts) -> Result<Option<EhrId>, RestError> {
    let Some(raw) = params::query_param(parts.query.as_deref(), "ehr_id")? else {
        return Ok(None);
    };
    raw.parse::<EhrId>().map(Some).map_err(|e| {
        RestError::from(ApiError::BadRequest(format!(
            "query parameter `ehr_id` is not a well-formed EHR identifier: {e}"
        )))
    })
}
