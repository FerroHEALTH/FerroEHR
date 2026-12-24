// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `COMPOSITION` resource + its item tags.
//!
//! Spec: `docs/specs/openehr/ITS-REST/specifications/docs/ehr/` (COMPOSITION) +
//! `specifications/operations/{composition_create,composition_get,
//! composition_update,composition_delete,composition_tags_get,
//! composition_tags_update,composition_tags_delete}.yaml`.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use axum::response::Response;
use http::{HeaderValue, StatusCode, header};
use serde::Serialize;
use serde_json::Value;

use openehr_base::prelude::UidBasedId;

use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::generated::ehr::{
    CompositionCreateParams, CompositionDeleteParams, CompositionGetParams,
    CompositionTagsDeleteParams, CompositionTagsGetParams, CompositionTagsUpdateParams,
    CompositionUpdateParams,
};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::Composition;

use ferroehr::access_eval::alongside::Use;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::ehr::composition_read::{JudgedRead, VersionAhead};
use ferroehr::service::ehr::rendered::RenderSlot;
use ferroehr::service::response::{RawServiceResponse, ReadBody, ResourceMeta, ServiceResponse};
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::change::Committed;
use ferroehr::versioning::notice::Notice;

use ferroehr::versioning::object_version_id::{UidAddress, parse_uid_based_id};

use crate::api::RequestParts;
use crate::api::item_tags;
use crate::extensions::access::pep::CompositionScope;
use crate::extensions::access::{admission, delay, ehr_access};
use crate::negotiate;
use crate::negotiate::WireFormat;
use crate::negotiate::prefer::AppliedPreference;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::{Tree, set_notices};
use crate::overview::version_id::{
    if_match_field, object_id_uuid, parse_ehr_id, parse_version_uid, require_if_match,
};
use crate::state::AppState;
use crate::system_log::middleware::AuditObject;
use ferroehr::telemetry::stage::{self, Stage};

/// The representations a COMPOSITION endpoint negotiates: canonical JSON/XML
/// plus the two Simplified data-instance forms (`Accept_LOCATABLE` /
/// `ContentType_LOCATABLE`). The mapping tables (`simplified_formats/master05`)
/// govern COMPOSITION content, so all four are supported here.
const COMPOSITION_FORMATS: &[WireFormat] = &[
    WireFormat::CanonicalJson,
    WireFormat::CanonicalXml,
    WireFormat::Flat,
    WireFormat::Structured,
];

/// Decode a COMPOSITION request body per its `Content-Type`: canonical JSON/XML
/// through the RM decoder, FLAT/STRUCTURED through the Simplified-Formats
/// adapter. A `Content-Type` outside `ContentType_LOCATABLE` (e.g. the
/// Web Template media type, a deprecated `…schema+json`, or an unknown type) is
/// `415` (Resources.md §Simplified Formats MUST).
async fn decode_composition_body(
    state: &AppState,
    parts: &RequestParts,
) -> Result<Composition, RestError> {
    let (h, body) = (&parts.headers, &parts.body);
    match negotiate::content_type_format(h) {
        Some(WireFormat::CanonicalJson | WireFormat::CanonicalXml) => {
            if let Some(kept) = parts.composition.take() {
                return Ok(kept);
            }
            match canonical(h, body).await {
                Ok(decoded) => Ok(decoded),
                // NOTE: our own design (#5955), a refusal names a position in
                // the body, so a spooled body is refused as it was sent.
                Err(refused) => match as_sent(parts) {
                    Some(sent) => Err(canonical(h, &sent).await.err().unwrap_or(refused)),
                    None => Err(refused),
                },
            }
        }
        // The simplified body builds the typed COMPOSITION directly; a refusal
        // of the built RM is the template-mediated 422 (master04 §Validation).
        Some(format @ (WireFormat::Flat | WireFormat::Structured)) => {
            let structured = format == WireFormat::Structured;
            ferroehr::db::acquire::release_held();
            let decoded =
                crate::formats::dispatch::composition_from_simplified(state, h, body, structured);
            stage::instrument(Stage::Decode, decoded).await
        }
        _ => Err(RestError::from(ApiError::UnsupportedMediaType(
            "a COMPOSITION is committed as application/json, application/xml, \
             application/openehr.wt.flat+json, or application/openehr.wt.structured+json"
                .to_owned(),
        ))),
    }
}

/// The canonical COMPOSITION `body` decodes to, a large one on the CPU pool.
///
/// # Errors
/// The decode's refusal.
pub(crate) async fn canonical(
    headers: &http::HeaderMap,
    body: &bytes::Bytes,
) -> Result<Composition, RestError> {
    if body.len() >= ferroehr::cpu_pool::LARGE_BODY_BYTES {
        decoded_on_the_pool(headers.clone(), body.clone()).await
    } else {
        Ok(negotiate::decode::rm_value::<Composition>(headers, body)?)
    }
}

/// The body as the client sent it, when its multimedia data was spooled out
/// of it as it streamed in.
#[cfg(feature = "multimedia")]
fn as_sent(parts: &RequestParts) -> Option<bytes::Bytes> {
    let guard = parts.spooled.as_ref().filter(|g| !g.is_empty())?;
    Some(guard.original(&parts.body))
}

/// The slim twin: no body is spooled.
#[cfg(not(feature = "multimedia"))]
const fn as_sent(_parts: &RequestParts) -> Option<bytes::Bytes> {
    None
}

/// The canonical COMPOSITION a large `body` decodes to, decoded on the bounded
/// CPU pool: 43 MiB of JSON holds a thread for tens of milliseconds, and on an
/// async worker it would hold every request queued beside it (#7225).
///
/// # Errors
/// The decode's refusal, and a `500` when the runtime shuts down first.
pub(crate) async fn decoded_on_the_pool(
    headers: http::HeaderMap,
    body: bytes::Bytes,
) -> Result<Composition, RestError> {
    ferroehr::db::acquire::release_held();
    let decoded = ferroehr::cpu_pool::run(move || {
        negotiate::decode::rm_value::<Composition>(&headers, &body)
    })
    .await
    .map_err(|e| {
        RestError::from(crate::overview::error::internal_fault_caused(
            "decode the request body",
            &e,
        ))
    })?;
    Ok(decoded?)
}

/// Gives back the request body once the COMPOSITION is decoded from it: the
/// commit holds the typed value from here on, and a 32 MiB `DV_MULTIMEDIA` is
/// 43 MiB of body that would otherwise stay resident through the offload
/// and the write (#7226).
pub(super) fn release_body(parts: &mut RequestParts) {
    drop(std::mem::take(&mut parts.body));
}

/// `composition_create` — commit a new COMPOSITION into an EHR.
///
/// # Errors
/// The parameter, body-decode, commit and item-tag rejections the operation
/// declares.
pub(crate) async fn create(
    state: AppState,
    mut parts: RequestParts,
) -> Result<Response, RestError> {
    let created = StatusCode::CREATED;
    let base = state.config().api.base_path.clone();
    let p = parts.decode(
        CompositionCreateParams::from_request,
        CompositionCreateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let body = decode_composition_body(&state, &parts).await?;
    release_body(&mut parts);
    let h = &parts.headers;
    let uv = crate::overview::committal::write_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        body,
        None,
    )?;
    // Tags are judged before the commit, so a defective tag refuses while
    // nothing is durable; the write itself stays post-commit.
    let pending_tags = item_tags::pending(h)?;
    let committed = Box::pin(state.backend().create_composition(ehr_id, uv)).await?;
    let uid = committed.version_uid();
    let stored_tags = item_tags::persist(
        &state,
        item_tags::TagTarget::EhrContent {
            ehr_id,
            target_type: "COMPOSITION",
        },
        &uid,
        pending_tags,
    )
    .await?;
    let meta = commit_meta(ehr_id, uid, &committed);
    let notices = meta.clone();
    let mut resp =
        composition_write_response(&state, h, &base, ehr_id, meta, created, created).await?;
    set_notices(&mut resp, &state.config().api.extensions_path(), &notices);
    stored_tags.echo(&mut resp);
    Ok(resp)
}

/// The version `composition_get` reads beside its access decision once the
/// request is admitted (#5959), `None` for a read at an instant or under the
/// EHDS Art. 3(3) delay, which no object row judges.
///
/// # Errors
/// [`admission::admitted`]'s error when the request is not admitted.
async fn version_ahead(
    state: &AppState,
    vo_id: VoId,
    version: Option<&ObjectVersionId>,
    at_time: bool,
) -> Result<Option<admission::Ahead<VersionAhead>>, RestError> {
    if at_time || delay::applies(state, "composition_get") {
        admission::admitted().await?;
        return Ok(None);
    }
    // NOTE: our own design (#5959), a read the object's own row may judge reads its version
    // beside the access decision's party read, and uses it only once the decision admits it.
    let (backend, version) = (state.backend_handle(), version.cloned());
    let ahead = admission::read_once_admitted(Use::ItemJudged, async move {
        backend.composition_ahead(vo_id, version.as_ref()).await
    });
    Ok(Some(ahead.await?))
}

/// The read of `composition_get` whose object row judges it under
/// `deferred`: the version `ahead` read beside the decision, else read now.
///
/// # Errors
/// A `500` when the read made beside the decision ended unanswered.
async fn judged_on(
    state: &AppState,
    deferred: &ehr_access::Deferred,
    ehr_id: EhrId,
    uid: &UidAddress,
    ahead: Option<admission::Ahead<VersionAhead>>,
) -> Result<JudgedRead, RestError> {
    let backend = state.backend();
    let version = uid.version.as_ref();
    let ahead = match ahead {
        Some(ahead) => ahead.read().await?,
        None => backend.composition_ahead(uid.vo_id, version).await,
    };
    Ok(backend
        .composition_judged_on(&deferred.access, ehr_id, uid.vo_id, version, ahead)
        .await)
}

/// `composition_get` — serve a COMPOSITION at a version, an instant, or its
/// latest.
///
/// # Errors
/// The parameter and read rejections the operation declares, plus a `406` for
/// an unfulfillable `Accept`.
pub(crate) async fn get(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        CompositionGetParams::from_request,
        CompositionGetParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let uid = parse_uid_based_id(&p.uid_based_id)?;
    let addressed = uid.version.is_some();
    // A bare COMPOSITION carries no `commit_audit`, so `Last-Modified`
    // (Requests_and_responses.md §"ETag and Last-Modified") comes from the
    // version row the service reads alongside the body.
    let at_time = p.version_at_time.is_some();
    let ahead = Box::pin(version_ahead(
        &state,
        uid.vo_id,
        uid.version.as_ref(),
        at_time,
    ))
    .await?;
    let deferred = match ehr_access::deferred(&state, "composition_get", &parts).await {
        Ok(deferred) => deferred,
        Err(refusal) => return Ok(*refusal),
    };
    let read = if let Some(deferred) = deferred {
        let judged = Box::pin(judged_on(&state, &deferred, ehr_id, &uid, ahead)).await?;
        let admitted = ehr_access::admit_read(
            &state,
            "composition_get",
            &deferred,
            &p.uid_based_id,
            judged,
        );
        match admitted.await {
            Ok(read) => read?,
            Err(refusal) => return Ok(*refusal),
        }
    } else if let Some(ovid) = uid.version {
        state.backend().composition_at_version(ehr_id, ovid).await?
    } else {
        state
            .backend()
            .composition_at_time(ehr_id, uid.vo_id, p.version_at_time)
            .await?
    };
    let RawServiceResponse {
        body,
        meta,
        rendered,
    } = read;
    // A read by version id whose `If-None-Match` names the version answers
    // `304` once judged (RFC 9110 §15.4.5); the version never changes (RM
    // common master06 §Version Identification).
    if addressed
        && let Some(meta) = &meta
        && let Some(mut resp) = negotiate::resource::not_modified(h, meta, Tree::Ehr)
    {
        if state.precompressed().varies() {
            resp.headers_mut()
                .append(header::VARY, HeaderValue::from_static("accept-encoding"));
        }
        return Ok(resp);
    }
    // NOTE: our own design (#6255), the last statement has answered, so the render holds no
    // connection; a render that needs the store again checks out through the request scope.
    ferroehr::db::acquire::release_held();
    let rendered = render_read(&state, &parts, (body, rendered), meta);
    stage::instrument(Stage::Encode, rendered).await
}

/// Renders the COMPOSITION a `composition_get` read in the representation
/// `Accept` names, with the version-identity headers of `meta`.
///
/// # Errors
/// A `500` for a stored body that does not read back, and the simplified
/// renderers' refusals.
async fn render_read(
    state: &AppState,
    parts: &RequestParts,
    (body, rendered): (ReadBody, Option<Box<RenderSlot>>),
    meta: Option<ResourceMeta>,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let q = parts.query.as_deref();
    let ok = StatusCode::OK;
    let served = state.precompressed();
    // A plain JSON accept with no multimedia expansion serves the stored
    // bytes verbatim (the body is uid-stamped at commit); the rest parse.
    let expand = super::expand_requested(q)?;
    let accept = negotiate::resolve_accept(h, COMPOSITION_FORMATS, WireFormat::CanonicalJson);
    if !expand
        && let (Some(slot), ReadBody::RawJson(text)) = (&rendered, &body)
        && let Some(out) = crate::formats::rendered::composition(state, h, accept, slot, text).await
    {
        return Ok(versioned(out, meta.as_ref()));
    }
    // A simplified accept with no multimedia expansion reads the stored text
    // straight into typed RM and flattens it (#6003).
    if let Some(fmt @ (WireFormat::Flat | WireFormat::Structured)) = accept
        && !expand
        && !body.is_null()
    {
        let out =
            crate::formats::dispatch::composition_simplified_read(state, ok, body, fmt).await?;
        return Ok(versioned(out, meta.as_ref()));
    }
    let mut body = match body {
        raw @ ReadBody::RawJson(_)
            if !expand
                && matches!(
                    accept,
                    Some(WireFormat::CanonicalJson | WireFormat::CanonicalXml)
                ) =>
        {
            let read = (raw, served);
            let out = negotiate::body::respond_read::<Composition>(h, ok, read, "composition");
            return Ok(versioned(out, meta.as_ref()));
        }
        other => stored_body(other)?,
    };
    // A deleted version resolves to a null body → 204 No Content
    // (composition_get.yaml `204_because_deleted*`).
    if body.is_null() {
        return Ok(negotiate::body::empty(StatusCode::NO_CONTENT));
    }
    body = super::expand_multimedia_if_requested(state, q, body).await?;
    if expand && accept == Some(WireFormat::CanonicalJson) {
        let text = super::encoded_on_the_pool(body).await?;
        let read = (text, served);
        let out = negotiate::body::respond_read::<Composition>(h, ok, read, "composition");
        return Ok(versioned(out, meta.as_ref()));
    }
    // "The `ETag` value is independent of its resource serialization format
    // (JSON/XML)" (§"ETag and Last-Modified"), so the simplified
    // representations carry the version-identity headers too.
    match accept {
        Some(WireFormat::Flat) => {
            let out = crate::formats::dispatch::composition_flat_response(state, ok, &body).await?;
            return Ok(versioned(out, meta.as_ref()));
        }
        Some(WireFormat::Structured) => {
            let out =
                crate::formats::dispatch::composition_structured_response(state, ok, &body).await?;
            return Ok(versioned(out, meta.as_ref()));
        }
        _ => {}
    }
    // `ETag` and `Last-Modified` both SHOULD accompany a resource with a
    // unique state identifier (§"ETag and Last-Modified").
    let resp = ServiceResponse { body, meta };
    let headers = h.clone();
    super::answered(expand, move || {
        negotiate::resource::read_rm::<Composition>(&headers, &resp, "composition")
    })
    .await
}

/// `out` with the version-identity headers of `meta`, when the read has one.
fn versioned(mut out: Response, meta: Option<&ResourceMeta>) -> Response {
    if let Some(meta) = meta {
        negotiate::resource::set_versioning_headers(&mut out, meta, Tree::Ehr);
    }
    out
}

/// `composition_update` — commit a new version of a COMPOSITION.
///
/// # Errors
/// The parameter, body-decode, precondition and commit rejections the
/// operation declares.
pub(crate) async fn update(
    state: AppState,
    mut parts: RequestParts,
) -> Result<Response, RestError> {
    let ok = StatusCode::OK;
    let no_content = StatusCode::NO_CONTENT;
    let base = state.config().api.base_path.clone();
    let p = parts.decode(
        CompositionUpdateParams::from_request,
        CompositionUpdateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let uid = parse_uid_based_id(&p.uid_based_id)?;
    let body = decode_composition_body(&state, &parts).await?;
    release_body(&mut parts);
    let h = &parts.headers;
    // A body `uid` must name the same versioned object as the path.
    // NOTE: OAS-grounded (docs text silent) with no assigned status; the
    // fitting released row is 422 (Requests_and_responses.md §HTTP status codes).
    if let Some(body_uid) = body.uid.as_ref() {
        // A body `uid` names its versioned object through the
        // `OBJECT_VERSION_ID.object_id` (BASE `base_types` §Functions); a
        // HIER_OBJECT_ID names no VERSION, so it fails the comparison.
        let body_vo = match body_uid {
            UidBasedId::ObjectVersionId(ovid) => object_id_uuid(ovid),
            UidBasedId::HierObjectId(_) => None,
        };
        if body_vo != Some(uid.vo_id.0) {
            return Err(ApiError::Unprocessable(format!(
                "the body COMPOSITION.uid {:?} does not identify the \
                         versioned object addressed by the request path ({})",
                body_uid.value(),
                uid.vo_id
            ))
            .into());
        }
    }
    let uv = crate::overview::committal::write_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        body,
        Some(require_if_match(&p.if_match)?),
    )?;
    let pending_tags = item_tags::pending(h)?;
    match state
        .backend()
        .update_composition(ehr_id, uid.vo_id, uv)
        .await
    {
        Ok(committed) => {
            let new_uid = committed.version_uid();
            let stored_tags = item_tags::persist(
                &state,
                item_tags::TagTarget::EhrContent {
                    ehr_id,
                    target_type: "COMPOSITION",
                },
                &new_uid,
                pending_tags,
            )
            .await?;
            let meta = commit_meta(ehr_id, new_uid, &committed);
            // The minimal-preference update is 204: "If no response body is
            // returned, the service SHOULD use `204 No Content`" (§"Prefer
            // minimal…"); create stays 201-only (composition_create.yaml).
            let notices = meta.clone();
            let mut resp =
                composition_write_response(&state, h, &base, ehr_id, meta, no_content, ok).await?;
            set_notices(&mut resp, &state.config().api.extensions_path(), &notices);
            stored_tags.echo(&mut resp);
            Ok(resp)
        }
        Err(e @ ferroehr::error::ServiceError::VersionConflict(_)) => {
            Ok(with_latest(&state, (ehr_id, uid.vo_id), e).await)
        }
        Err(e) => Err(RestError::from(e)),
    }
}

/// `composition_delete` — commit a `523|deleted|` version of a COMPOSITION.
///
/// # Errors
/// The parameter, precondition and commit rejections the operation declares.
pub(crate) async fn delete(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let scope = CompositionScope::current("composition_delete");
    let (ehr_id, ovid, vo_id, request) = match delete_request(&state, &parts) {
        Ok(asked) => asked,
        // NOTE: SMART on openEHR master08 §Resource Scopes, a delete refused before its gate
        // read answers the scope's 403 first, as when the pre-check read the template (#6271).
        Err(error) => return scope.refused_unread(&state, &parts).await.ok_or(error),
    };
    match state
        .backend()
        .delete_composition(ehr_id, &ovid, request, &scope)
        .await
    {
        Ok(committed) => {
            // A logical delete commits a `523|deleted|` VERSION, so its
            // commit instant is the resource's last modification
            // (RM common master06 §Logical Deletion).
            let uid = committed.version_uid();
            // The deleted version carries no content, so the access record is
            // classified by the version it deleted (EHDS Annex II 3.2(c)), which
            // the delete's gate read found (`Committed::deleted`).
            let resp = ServiceResponse::deleted(commit_meta(ehr_id, uid, &committed));
            Ok(negotiate::resource::deleted_with_headers(&resp))
        }
        // The 409 and the volunteered-If-Match 412 both carry the latest
        // `version_uid` in `ETag` (overview §"If-Match and accidental
        // overwrites").
        Err(
            e @ (ferroehr::error::ServiceError::Conflict(_)
            | ferroehr::error::ServiceError::VersionConflict(_)),
        ) => Ok(with_latest(&state, (ehr_id, vo_id), e).await),
        Err(ferroehr::error::ServiceError::ScopeRefused(_)) => Ok(scope.refusal()),
        Err(e) => Err(RestError::from(e)),
    }
}

/// The refusal `error` of a write to the COMPOSITION `vo_id` of `ehr_id`,
/// carrying its latest `version_uid` in `ETag` when it is known (overview
/// §"If-Match and accidental overwrites").
async fn with_latest(
    state: &AppState,
    (ehr_id, vo_id): (EhrId, VoId),
    error: ferroehr::error::ServiceError,
) -> Response {
    let meta = state
        .backend()
        .composition_latest_meta(ehr_id, vo_id)
        .await
        .ok()
        .flatten();
    negotiate::resource::error_with_meta(
        crate::overview::service_error::api_error(error),
        meta.as_ref(),
        Tree::Ehr,
    )
}

/// What a `composition_delete` asks, read off its parameters and committal
/// headers: the EHR, the version it deletes, its object and the write.
///
/// # Errors
/// The parameter and header rejections the operation declares.
fn delete_request(
    state: &AppState,
    parts: &RequestParts,
) -> Result<(EhrId, ObjectVersionId, VoId, WriteRequest), RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        CompositionDeleteParams::from_request,
        CompositionDeleteParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    // composition_delete.yaml: the uid_based_id MUST be an OBJECT_VERSION_ID
    // (the preceding_version_uid to delete); a bare HIER_OBJECT_ID → 400.
    let ovid = parse_version_uid(&p.uid_based_id)?;
    let vo_id = object_id_uuid(&ovid).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "OBJECT_VERSION_ID object_id is not a UUID: {}",
            p.uid_based_id
        ))
    })?;
    // The operation declares no `If-Match`, but a received one is honoured
    // (overview §"If-Match and accidental overwrites"); the service
    // evaluates it after its own pre-checks (RFC 9110 §13.2.1).
    let volunteered_if_match = if_match_field(h)?.map(require_if_match).transpose()?;
    // A DELETE commits a `523|deleted|` version, so the committal headers
    // apply here too (overview §"openehr-version and openehr-audit-details").
    let request = crate::overview::committal::delete_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        volunteered_if_match,
    )?;
    Ok((ehr_id, ovid, VoId(vo_id), request))
}

/// `composition_tags_get`: serve the item tags of a COMPOSITION.
///
/// # Errors
/// The parameter and read rejections the operation declares.
pub(crate) async fn tags_get(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        CompositionTagsGetParams::from_request,
        CompositionTagsGetParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let object = AuditObject {
        ehr_id: Some(ehr_id.to_string()),
        uid: Some(p.uid_based_id.clone()),
        ..AuditObject::default()
    };
    let tags = state
        .backend()
        .target_tags_get(ehr_id, parse_uid_based_id(&p.uid_based_id)?, "COMPOSITION")
        .await?;
    let mut resp = item_tags::listed(h, &tags);
    resp.extensions_mut().insert(object);
    Ok(resp)
}

/// `composition_tags_update` — replace the item tags of a COMPOSITION.
///
/// # Errors
/// The parameter rejections the operation declares, plus the body rejections
/// [`crate::overview::negotiate::decode::typed_json`] states.
pub(crate) async fn tags_update(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let p = parts.decode(
        CompositionTagsUpdateParams::from_request,
        CompositionTagsUpdateParams::PARAMS,
    )?;
    let target = item_tags::TagTarget::EhrContent {
        ehr_id: parse_ehr_id(&p.ehr_id)?,
        target_type: "COMPOSITION",
    };
    item_tags::replace(&state, target, p.uid_based_id, &parts).await
}

/// `composition_tags_delete` — remove one item tag of a COMPOSITION.
///
/// # Errors
/// The parameter and delete rejections the operation declares.
pub(crate) async fn tags_delete(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let no_content = StatusCode::NO_CONTENT;
    let p = parts.decode(
        CompositionTagsDeleteParams::from_request,
        CompositionTagsDeleteParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    state
        .backend()
        .target_tag_delete(
            ehr_id,
            parse_uid_based_id(&p.uid_based_id)?,
            "COMPOSITION",
            p.key,
        )
        .await?;
    Ok(negotiate::body::empty(no_content))
}

/// What a commit accepted without anyone checking it, for one version.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct Notices {
    /// The version the notices are of.
    version_uid: String,
    /// The notices, empty for a version without any.
    #[schema(value_type = Vec<Object>)]
    notices: Vec<Notice>,
}

/// `composition_notices` — what the commit of one version accepted without
/// anyone checking it. Our own extension.
///
/// # Errors
/// The parameter rejections, and those of the read of the version itself.
pub(crate) async fn notices(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let named = |name: &str| {
        parts.path.get(name).ok_or_else(|| {
            RestError::from(ApiError::BadRequest(format!(
                "missing path parameter '{name}'"
            )))
        })
    };
    let ehr_id = parse_ehr_id(named("ehr_id")?)?;
    let version_uid = parse_version_uid(named("uid_based_id")?)?;
    let served = Notices {
        version_uid: version_uid.value().to_owned(),
        notices: Vec::new(),
    };
    let (notices, meta) = state
        .backend()
        .composition_notices(ehr_id, version_uid)
        .await?;
    let out = negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &Notices { notices, ..served },
    );
    Ok(versioned(out, meta.as_ref()))
}

/// Returns the committed version's [`ResourceMeta`]: its `OBJECT_VERSION_ID`
/// and the commit instant ITS-REST derives `Last-Modified` from
/// (`Requests_and_responses.md` §"`ETag` and Last-Modified").
fn commit_meta(ehr_id: EhrId, uid: String, committed: &Committed) -> ResourceMeta {
    ResourceMeta::new(ehr_id.to_string(), uid)
        .with_last_modified(committed.time_committed)
        .with_content(committed.content_ids().into_iter().collect())
        .with_unchecked([committed])
}

/// The typed value of a read body; the stored text is our own jsonb
/// rendering, so a body that does not parse is an internal fault.
pub(super) fn stored_body(body: ReadBody) -> Result<Value, RestError> {
    body.into_value().map_err(|e| {
        RestError::from(crate::overview::error::internal_fault(
            "re-parse the stored body",
            &e,
        ))
    })
}

/// Render a COMPOSITION create/update response: FLAT/STRUCTURED interop bodies
/// when requested (always the representation), else the canonical
/// `ETag`/`Last-Modified`/`Location` + `Prefer` write response.
///
/// The version a body renders is read first, so the encode holds no
/// connection (#5774).
async fn composition_write_response(
    state: &AppState,
    h: &http::HeaderMap,
    base: &str,
    ehr_id: EhrId,
    meta: ResourceMeta,
    minimal: StatusCode,
    repr: StatusCode,
) -> Result<Response, RestError> {
    let simplified =
        match negotiate::resolve_accept(h, COMPOSITION_FORMATS, WireFormat::CanonicalJson) {
            Some(fmt @ (WireFormat::Flat | WireFormat::Structured)) => Some(fmt),
            _ => None,
        };
    let read = if simplified.is_some()
        || negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation)
    {
        let ovid = parse_version_uid(&meta.uid)?;
        state
            .backend()
            .composition_at_version(ehr_id, ovid)
            .await?
            .body
    } else {
        ReadBody::Value(Value::Null)
    };
    ferroehr::db::acquire::release_held();
    let rendered = async {
        let Some(fmt) = simplified else {
            return Ok(negotiate::resource::write_read_rm::<Composition>(
                h,
                base,
                (minimal, repr),
                Some("composition"),
                &meta,
                (read, state.precompressed()),
                "composition",
            ));
        };
        let mut out =
            crate::formats::dispatch::composition_simplified_read(state, repr, read, fmt).await?;
        // `Location` is required on a `201` regardless of body form
        // (RFC 7231 §6.3.2), so the simplified representations get the same
        // version-identity headers.
        negotiate::resource::set_resource_headers(
            &mut out,
            base,
            Tree::Ehr,
            Some("composition"),
            &meta,
        );
        // NOTE: a Simplified-Formats commit returns the body in the negotiated
        // form (`Accept` decides, not `Prefer`), so the applied preference is
        // representation (§Representation details negotiation).
        negotiate::prefer::set_preference_applied(&mut out, AppliedPreference::Representation);
        Ok(out)
    };
    stage::instrument(Stage::Encode, rendered).await
}
