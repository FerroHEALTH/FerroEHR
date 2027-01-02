// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR` resource + EHR-level item tags.
//!
//! Spec: `docs/specs/openehr/ITS-REST/specifications/docs/ehr/` (EHR API) +
//! `specifications/operations/{ehr_get_by_subject,ehr_create,
//! ehr_create_with_id,ehr_get_by_id,ehr_tags_get}.yaml`.

use axum::response::{IntoResponse as _, Response};
use http::{HeaderValue, StatusCode, header};

use openehr_its::rest::generated::ehr::{
    EhrCreateParams, EhrCreateWithIdParams, EhrGetByIdParams, EhrGetBySubjectParams,
    EhrTagsGetParams,
};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::{Ehr, EhrStatus};

use ferroehr::access_eval::alongside::Use;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::content::Content;
use ferroehr::service::response::{ResourceMeta, ServiceResponse};
use ferroehr::storage::access_projection::EhrSubject;
use ferroehr::storage::ehr_repo::RecordNotices;

use crate::api::RequestParts;
use crate::extensions::access::{admission, ehr_access};
use crate::negotiate;
use crate::negotiate::resource::{Stored, Tree};
use crate::overview::error::RestError;
use crate::overview::version_id::parse_ehr_id;
use crate::state::AppState;
use crate::system_log::middleware::AuditObject;

/// What a look-up by subject answers of the EHR that names the reference.
enum Looked {
    /// The EHR, or the refusal of a read of it, for the caller who looked.
    Answered(EhrId, Response),
    /// No EHR the caller can find names the reference.
    Missing(ServiceError),
}

/// Answers of `named`, the EHR a look-up found under `namespace`, what a read
/// of it by its id answers the caller.
///
/// No openEHR spec governs whom a record is refused: our own design (#6106).
async fn looked_up(
    state: &AppState,
    headers: &http::HeaderMap,
    named: Option<EhrId>,
    namespace: &str,
) -> Result<Looked, RestError> {
    let mut found = named;
    if let Some(ehr_id) = named
        && let Err(refusal) = ehr_access::enforce_each(state, "ehr_get_by_subject", &[ehr_id]).await
    {
        if refusal.status() != StatusCode::NOT_FOUND {
            return Ok(refused(ehr_id, *refusal));
        }
        // NOTE: our own design (#6106), the `404` of a read by id names the id, which an EHR
        // erased since the look-up found it does not tell.
        found = None;
    }
    let read = state.backend().ehr_read_for_subject(found, namespace).await;
    match (read, found) {
        (Ok(read), _) => Ok(Looked::Answered(
            parse_ehr_id(read.body.ehr_id.value())?,
            ehr_read_response(headers, StatusCode::OK, &read),
        )),
        (Err(missing @ ServiceError::NotFound(_)), _) => Ok(Looked::Missing(missing)),
        (Err(restricted @ ServiceError::Restricted(_)), Some(ehr_id)) => {
            Ok(refused(ehr_id, RestError::from(restricted).into_response()))
        }
        (Err(error), _) => Err(error.into()),
    }
}

/// The look-up that `refusal` answers, which the access log has against
/// `ehr_id`, the record the request does not name.
fn refused(ehr_id: EhrId, mut refusal: Response) -> Looked {
    refusal.extensions_mut().insert(AuditObject {
        ehr_id: Some(ehr_id.to_string()),
        ..AuditObject::default()
    });
    Looked::Answered(ehr_id, refusal)
}

/// The `ehr_get_by_subject` operation.
pub(crate) async fn get_by_subject(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    // EHR / EHR_STATUS have no Simplified-Formats mapping (they are not
    // templated) — a simplified Content-Type/Accept is rejected uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let p = parts.decode(
        EhrGetBySubjectParams::from_request,
        EhrGetBySubjectParams::PARAMS,
    )?;
    let backend = state.backend();
    let named = backend
        .ehr_id_for_subject(&p.subject_id, &p.subject_namespace)
        .await?;
    let looked = looked_up(&state, h, named, &p.subject_namespace).await?;
    let found = match &looked {
        Looked::Answered(ehr_id, _) => Some(*ehr_id),
        Looked::Missing(_) => None,
    };
    // NOTE: ITS-REST 1.1.0 `ehr_get_by_subject` answers the one EHR that names the reference; that
    // the person has others is said beside it (RFC 8288), our own design (#8330).
    let subject = EhrSubject::new(p.subject_namespace.as_str(), p.subject_id.as_str());
    let others = backend.other_ehrs_of_subject(&subject, found).await?;
    // 200_EHR: the weak ETag off `EHR.ehr_id.value` — the ITS-REST
    // overview's own example source for a resource with a unique
    // state identifier (Requests_and_responses.md §"ETag and
    // Last-Modified": the value "is usually taken from e.g.
    // VERSIONED_OBJECT.uid.value, VERSION.uid.value,
    // EHR.ehr_id.value"). No Location on a GET (§Location).
    let mut out = match looked {
        Looked::Answered(_, answer) => answer,
        Looked::Missing(error) => {
            let mut missing = RestError::from(error).into_response();
            let notices = RecordNotices {
                in_doubt_since: backend.doubt_without_a_record(&subject).await?,
                ..RecordNotices::default()
            };
            negotiate::notices::set_record_notices(&mut missing, notices);
            missing
        }
    };
    relate(&mut out, &state.config().api.base_path, &others)?;
    Ok(out)
}

/// Names each of `others` on `out` as a related resource under `base` (RFC
/// 8288 §3, the registered relation `related`).
fn relate(out: &mut Response, base: &str, others: &[EhrId]) -> Result<(), RestError> {
    for other in others {
        let link = HeaderValue::try_from(format!("<{base}/ehr/{other}>; rel=\"related\""))
            .map_err(|error| ServiceError::internal("name another EHR in a Link", error))?;
        out.headers_mut().append(header::LINK, link);
    }
    Ok(())
}

/// The `ehr_create` operation.
pub(crate) async fn create(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    // The configured base path, for building `Location` URLs.
    let base = state.config().api.base_path.clone();
    // EHR / EHR_STATUS have no Simplified-Formats mapping (they are not
    // templated) — a simplified Content-Type/Accept is rejected uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let _p = parts.decode(EhrCreateParams::from_request, EhrCreateParams::PARAMS)?;
    let status = negotiate::decode::optional_rm_content::<EhrStatus>(h, &parts.body, "EHR_STATUS")?;
    // The service returns the created EHR's own resource metadata
    // (ehr_id + creation instant) — the write path never rebuilds a
    // metadata-less envelope, so `Last-Modified` survives to the wire.
    let request = create_request(h, status, state.config().api.system_id())?;
    let (ehr_id, meta) = Box::pin(state.backend().create_ehr_content(request)).await?;
    Ok(ehr_write_response(&state, h, &base, ehr_id, &meta).await)
}

/// The `ehr_create_with_id` operation.
pub(crate) async fn create_with_id(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    // The configured base path, for building `Location` URLs.
    let base = state.config().api.base_path.clone();
    // EHR / EHR_STATUS have no Simplified-Formats mapping (they are not
    // templated) — a simplified Content-Type/Accept is rejected uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let p = parts.decode(
        EhrCreateWithIdParams::from_request,
        EhrCreateWithIdParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let status = negotiate::decode::optional_rm_content::<EhrStatus>(h, &parts.body, "EHR_STATUS")?;
    let request = create_request(h, status, state.config().api.system_id())?;
    let meta = Box::pin(state.backend().create_ehr_with_id_content(ehr_id, request)).await?;
    Ok(ehr_write_response(&state, h, &base, ehr_id, &meta).await)
}

/// The `ehr_get_by_id` operation.
pub(crate) async fn get_by_id(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let ok = StatusCode::OK;
    // EHR / EHR_STATUS have no Simplified-Formats mapping (they are not
    // templated) — a simplified Content-Type/Accept is rejected uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let p = parts.decode(EhrGetByIdParams::from_request, EhrGetByIdParams::PARAMS)?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    // NOTE: our own design (#5959), the EHR's one statement runs beside the access decision's
    // party read, and nothing of it is served before the decision admits the request.
    let backend = state.backend_handle();
    let ahead = admission::read_once_admitted(Use::Admitted, async move {
        backend.ehr_read_ahead(ehr_id).await
    })
    .await?
    .read()
    .await?;
    let read = ahead.served(state.backend(), ehr_id).await?;
    Ok(ehr_read_response(h, ok, &read))
}

/// The `ehr_tags_get` operation.
pub(crate) async fn tags_get(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let ok = StatusCode::OK;
    // EHR / EHR_STATUS have no Simplified-Formats mapping (they are not
    // templated) — a simplified Content-Type/Accept is rejected uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let p = parts.decode(EhrTagsGetParams::from_request, EhrTagsGetParams::PARAMS)?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let tags = state
        .backend()
        .ehr_tags_get(
            ehr_id,
            p.tag_key.as_deref(),
            p.tag_value.as_deref(),
            p.tag_target_path.as_deref(),
        )
        .await?;
    Ok(negotiate::body::respond(
        h,
        ok,
        &openehr_its::json::to_canonical_value(&tags),
    ))
}

/// The committal metadata of an EHR create, when the request carried the
/// `openehr-version` / `openehr-audit-details` headers.
///
/// EHR creation is a commit on change-controlled content: "the result should
/// be a root EHR object, an EHR Status object, and an EHR Access object …
/// created and committed in a Contribution" (RM ehr `master04-ehr_package.adoc`
/// §EHR Creation), and the `EHR_STATUS` is one of the change-controlled
/// resources the merge rule names. So the ITS-REST MUST applies to `POST /ehr`
/// and `PUT /ehr/{ehr_id}` exactly as it does to a COMPOSITION write
/// (`Requests_and_responses.md` §"openehr-version and openehr-audit-details":
/// the headers MUST be accepted on `PUT`, `POST` and `DELETE`, and "whatever
/// is provided it MUST be merged with the default VERSION and
/// `VERSION.audit_details` attributes on commit runtime").
///
/// # Errors
/// [`ApiError::BadRequest`] when a committal header carries a malformed
/// identifier.
fn create_request(
    headers: &http::HeaderMap,
    status: Option<Content<EhrStatus>>,
    system_id: &str,
) -> Result<ferroehr::service::version_update::WriteRequest<Option<Content<EhrStatus>>>, ApiError> {
    crate::overview::committal::write_request(
        headers,
        ferroehr::versioning::committer::request_committer(system_id),
        status,
        None,
    )
}

/// Render an EHR read (`200_EHR`) with the weak `ETag` carrying
/// `EHR.ehr_id.value` and the `Last-Modified` of the latest change to the
/// served EHR: ITS-REST overview §"`ETag` and Last-Modified", "Both `ETag` and
/// `Last-Modified` SHOULD be included in responses for VERSION,
/// `VERSIONED_OBJECT`, or other resources that have versioning or unique state
/// identifiers". The EHR's creating commit dates it until a folder hierarchy
/// joins or leaves `EHR.folders`.
fn ehr_read_response(
    h: &http::HeaderMap,
    status: StatusCode,
    read: &ServiceResponse<Ehr>,
) -> Response {
    let mut out = negotiate::body::respond_typed(h, status, &read.body, super::EHR_ROOT_TAG);
    negotiate::resource::set_etag(&mut out, read.body.ehr_id.value());
    if let Some(meta) = &read.meta {
        if let Some(at) = meta.last_modified {
            negotiate::resource::set_last_modified(&mut out, at);
        }
        negotiate::notices::set_record_notices(&mut out, meta.record_notices());
    }
    out
}

/// Render an EHR create response (`201_EHR)`: `ETag(ehr_id)` +
/// `Last-Modified` + `Location`, with the RM `EHR` body only on
/// `Prefer: return=representation`.
///
/// `meta` comes straight from the service create (the `ehr_id` plus the
/// creating CONTRIBUTION's commit instant), so the `Last-Modified` the
/// ITS-REST overview §"`ETag` and Last-Modified" asks for is not lost between
/// the commit and the wire.
async fn ehr_write_response(
    state: &AppState,
    h: &http::HeaderMap,
    base: &str,
    ehr_id: EhrId,
    meta: &ResourceMeta,
) -> Response {
    let created = StatusCode::CREATED;
    let stored = Stored {
        headers: h,
        base_path: base,
        tree: Tree::Ehr,
        segment: None,
        statuses: (created, created),
        meta: Some(meta),
    };
    stored
        .answer(|| async {
            // The create-time stash holds the body built from the commit; a
            // full read answers when the entry is gone.
            let ehr = state.backend().ehr_created_object(ehr_id).await?;
            Ok(negotiate::body::respond_typed(
                h,
                created,
                &ehr,
                super::EHR_ROOT_TAG,
            ))
        })
        .await
}
