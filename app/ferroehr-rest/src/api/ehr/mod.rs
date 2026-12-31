// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ITS-REST ehr API (Release-1.1.0, STABLE).
//!
//! Governing spec: `docs/specs/openehr/ITS-REST/specifications/docs/ehr/` and
//! the `ehr-*.openapi.yaml` OAS group generated into `openehr_its::rest`.
//!
//! Each operation's handler lives in one of seven resource modules, one per
//! spec resource boundary: [`ehr_resource`], [`ehr_status`],
//! [`versioned_ehr_status`], [`composition`], [`versioned_composition`],
//! [`directory`] and [`contribution`]. [`ehr_access`] declares FerroEHR's own
//! `EHR_ACCESS` reads, which run the `EHR_STATUS` read handlers for the
//! `EHR_ACCESS` class (`EhrObjectType`).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

pub mod access_delay;
pub mod composition;
mod composition_notices;
pub mod contribution;
pub mod directory;
pub mod ehr_access;
pub mod ehr_resource;
pub mod ehr_status;
pub mod openapi_routes;
pub mod versioned_composition;
pub mod versioned_ehr_status;

// COMPOSITION + CONTRIBUTION negotiate the Simplified-Formats (FLAT/STRUCTURED)
// representations through the shared `crate::formats::dispatch` adapter, called
// by its full path (no module alias — every import names its defining module).

use http::HeaderMap;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::runtime::ApiError;
use openehr_its::xml::runtime::ToXml;
use openehr_rm::prelude::{EhrAccess, EhrStatus, VersionedEhrAccess, VersionedEhrStatus};

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::response::{RawServiceResponse, ReadBody, ResourceMeta};

use crate::overview::error::RestError;
use crate::overview::negotiate::notices::set_missing_images;
use crate::overview::negotiate::{CANONICAL, WireFormat, resolve_accept};
use crate::overview::params::query_param;
use crate::overview::version_id::parse_version_uid;
use crate::state::AppState;

/// The canonical-XML root tag for a served VERSION envelope: the document
/// element the published ITS-XML schemas declare for the resource.
///
/// `Resources.md` §"XML Format" requires responses to "conform to the
/// [published XSDs]", and the schemas publish exactly one document element for a
/// VERSION, spelled identically in both lineages. `VERSION` is abstract there,
/// so the concrete subtype is named by `xsi:type` on that same root, which is
/// how an `IMPORTED_VERSION` stays distinguishable from an `ORIGINAL_VERSION`
/// (RM common master06 §Version and its Subtypes).
pub(crate) const VERSION_ROOT_TAG: &str = "version";

// NOTE: no specification governs this: our own design. No ITS-XML bundle declares an element for
// EHR, CONTRIBUTION, REVISION_HISTORY or a VERSIONED_OBJECT (VERSIONED_COMPOSITION, _EHR_STATUS,
// _EHR_ACCESS, _PARTY), so each root is named after its class (#4652).
/// The canonical-XML root tag of the `EHR` document.
pub(super) const EHR_ROOT_TAG: &str = "ehr";
/// The canonical-XML root tag of the `VERSIONED_COMPOSITION` document.
pub(super) const VERSIONED_COMPOSITION_ROOT_TAG: &str = "versioned_composition";
/// The canonical-XML root tag of the `VERSIONED_EHR_STATUS` document.
pub(super) const VERSIONED_EHR_STATUS_ROOT_TAG: &str = "versioned_ehr_status";
/// The canonical-XML root tag of the `VERSIONED_EHR_ACCESS` document.
pub(super) const VERSIONED_EHR_ACCESS_ROOT_TAG: &str = "versioned_ehr_access";
/// The canonical-XML root tag of the `REVISION_HISTORY` document.
pub(crate) const REVISION_HISTORY_ROOT_TAG: &str = "revision_history";
/// The canonical-XML root tag of the `CONTRIBUTION` document.
pub(crate) const CONTRIBUTION_ROOT_TAG: &str = "contribution";
/// The canonical-XML root tag of the `VERSIONED_PARTY` document.
pub(crate) const VERSIONED_PARTY_ROOT_TAG: &str = "versioned_party";

/// An RM object an EHR holds exactly one of (RM ehr, EHR class), as the
/// `EHR_STATUS` reads serve it and the `EHR_ACCESS` reads serve it the same way.
pub(crate) trait EhrObjectType: DeserializeOwned + ToXml {
    /// The object the service reads.
    const OBJECT: EhrObject;
    /// The canonical-XML root tag of its versioned object.
    const VERSIONED_ROOT_TAG: &str;
    /// Whether the object maps onto canonical XML. `EHR_ACCESS` does not: its
    /// settings are of a scheme no published class defines, and canonical XML
    /// maps only published classes (`openehr_its::xml::runtime`).
    const CANONICAL_XML: bool;
    /// Its versioned object.
    type Versioned: DeserializeOwned + ToXml;
}

impl EhrObjectType for EhrStatus {
    const OBJECT: EhrObject = EhrObject::Status;
    const VERSIONED_ROOT_TAG: &str = VERSIONED_EHR_STATUS_ROOT_TAG;
    const CANONICAL_XML: bool = true;
    type Versioned = VersionedEhrStatus;
}

impl EhrObjectType for EhrAccess {
    const OBJECT: EhrObject = EhrObject::Access;
    const VERSIONED_ROOT_TAG: &str = VERSIONED_EHR_ACCESS_ROOT_TAG;
    const CANONICAL_XML: bool = false;
    type Versioned = VersionedEhrAccess;
}

/// Refuses with `406` a request whose `Accept` wins canonical XML for an
/// object of `T` that has no canonical-XML mapping, which the service "cannot
/// fulfill" (`Resources.md` §"XML Format").
///
/// # Errors
/// [`ApiError::NotAcceptable`] for such a request.
pub(super) fn refuse_unmapped_xml<T: EhrObjectType>(headers: &HeaderMap) -> Result<(), RestError> {
    if !T::CANONICAL_XML
        && resolve_accept(headers, CANONICAL, WireFormat::CanonicalJson)
            == Some(WireFormat::CanonicalXml)
    {
        return Err(RestError::from(ApiError::NotAcceptable(
            "the settings of this object are of a scheme no canonical-XML class maps, so it is \
             served as application/json only"
                .to_owned(),
        )));
    }
    Ok(())
}

/// What a read did with the externalized media of its body.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Media {
    /// Whether the caller asked for them.
    expanded: bool,
    /// How many images the object store has lost.
    missing: usize,
}

/// `expanded`, and what the read did.
fn told(expanded: ferroehr::service::response::Expanded) -> (Value, Media) {
    let media = Media {
        expanded: true,
        missing: expanded.missing,
    };
    (expanded.body, media)
}

/// Re-inlines externalized `DV_MULTIMEDIA` content when the caller asked for it
/// with `?expand_multimedia=true`, verifying each blob's integrity.
///
/// NOTE: no openEHR spec governs this — our own design/extension, so the
/// parameter is read off the raw query string rather than a generated params
/// struct.
///
/// # Errors
/// Propagates the service's failure when the object store does not answer for a
/// referenced blob or the blob fails its integrity check, and the `400` of
/// [`expand_requested`]. A lost blob is counted in the [`Media`].
pub(super) async fn expand_multimedia_if_requested(
    state: &AppState,
    query: Option<&str>,
    body: Value,
) -> Result<(Value, Media), RestError> {
    if expand_requested(query)? {
        return Ok(told(state.backend().expand_multimedia(body).await?));
    }
    Ok((body, Media::default()))
}

/// [`expand_multimedia_if_requested`] over the content of `version`, a
/// `VERSION` ([`ferroehr::service::FerroEhrService::expand_version`]).
///
/// # Errors
/// As [`expand_multimedia_if_requested`].
pub(super) async fn expand_version_if_requested(
    state: &AppState,
    query: Option<&str>,
    version: Value,
) -> Result<(Value, Media), RestError> {
    if expand_requested(query)? {
        return Ok(told(state.backend().expand_version(version).await?));
    }
    Ok((version, Media::default()))
}

/// Verify a version-addressed read served the VERSION the path named: the
/// addressed `version_uid` must equal the served body's `uid.value` — the
/// stored full `object_id :: creating_system_id :: version_tree_id` identity
/// (ITS-REST overview `Resources.md` §Identifier types) — compared
/// case-insensitively (BASE master05 §"Composite Identifiers and Case").
/// A tree-only fetch would satisfy a fabricated `creating_system_id`; that
/// names no VERSION in this repository → 404. A body without a served uid
/// (nothing to verify against) passes.
pub(super) fn ensure_served_version(addressed: &str, body: &Value) -> Result<(), RestError> {
    match body
        .get("uid")
        .and_then(|u| u.get("value"))
        .and_then(Value::as_str)
    {
        Some(served) if !served.eq_ignore_ascii_case(addressed) => Err(RestError::from(
            ApiError::NotFound(format!("version {addressed}")),
        )),
        _ => Ok(()),
    }
}

/// [`expand_multimedia_if_requested`] over a read whose body may still be the
/// stored text: parsed only when the caller asked for the expansion.
pub(super) async fn expand_read_if_requested(
    state: &AppState,
    query: Option<&str>,
    resp: RawServiceResponse,
) -> Result<(RawServiceResponse, Media), RestError> {
    if !expand_requested(query)? {
        return Ok((resp, Media::default()));
    }
    let RawServiceResponse { body, meta, .. } = resp;
    let value = body.into_value().map_err(|e| {
        RestError::from(crate::overview::error::internal_fault(
            "re-parse the stored body",
            &e,
        ))
    })?;
    let (body, media) = told(state.backend().expand_multimedia(value).await?);
    let resp = RawServiceResponse {
        body: encoded_on_the_pool(body).await?,
        meta,
        rendered: None,
    };
    Ok((resp, media))
}

/// Whether the read asked for its externalized media re-inlined.
///
/// # Errors
/// A `400` when `expand_multimedia` is given more than once.
pub(super) fn expand_requested(query: Option<&str>) -> Result<bool, ApiError> {
    Ok(query_param(query, "expand_multimedia")?.as_deref() == Some("true"))
}

/// Builds the answer of a read, which counts the lost images of `media`, on the
/// bounded CPU pool when the read was expanded, and where it is otherwise:
/// re-typing a re-inlined 32 MiB `DV_MULTIMEDIA` for XML, or encoding it, holds a
/// thread for tens of milliseconds, and on an async worker it would hold every
/// request queued beside it (#7279).
///
/// # Errors
/// A `500` when the runtime shuts down first.
pub(super) async fn answered<F>(
    media: Media,
    answer: F,
) -> Result<axum::response::Response, RestError>
where
    F: FnOnce() -> axum::response::Response + Send + 'static,
{
    if !media.expanded {
        return Ok(answer());
    }
    let mut out = ferroehr::cpu_pool::run(answer).await.map_err(|e| {
        RestError::from(crate::overview::error::internal_fault_caused(
            "build the expanded answer",
            &e,
        ))
    })?;
    set_missing_images(&mut out, media.missing);
    Ok(out)
}

/// The canonical JSON text of an expanded `body`, encoded on the bounded CPU
/// pool, and `body` dropped once it is: a re-inlined 32 MiB `DV_MULTIMEDIA`
/// is about 43 MiB of text, whose encode would hold an async worker, and
/// whose value need not live beside its text (#7225).
///
/// # Errors
/// A `500` when the body does not encode or the runtime shuts down first.
pub(super) async fn encoded_on_the_pool(body: Value) -> Result<ReadBody, RestError> {
    let encoded = ferroehr::cpu_pool::run(move || encoded(body))
        .await
        .map_err(|e| {
            RestError::from(crate::overview::error::internal_fault_caused(
                "encode the expanded body",
                &e,
            ))
        })?;
    let text = encoded.map_err(|e| {
        RestError::from(crate::overview::error::internal_fault_caused(
            "encode the expanded body",
            &e,
        ))
    })?;
    Ok(ReadBody::RawJson(
        String::from_utf8(text)
            .map_err(|e| {
                RestError::from(crate::overview::error::internal_fault_caused(
                    "encode the expanded body",
                    &e,
                ))
            })?
            .into(),
    ))
}

/// The compact JSON text of `body`, written into one buffer sized from it,
/// with `body` dropped once its text exists.
///
/// # Errors
/// The `serde_json` refusal of a value that does not encode.
fn encoded(body: Value) -> Result<Vec<u8>, serde_json::Error> {
    let mut text = Vec::with_capacity(encoded_size(&body));
    serde_json::to_writer(&mut text, &body)?;
    drop(body);
    Ok(text)
}

/// About the length of the compact JSON text of `value`, a little above it
/// for text that needs no escapes, so its encode writes into one buffer that
/// never grows by reallocation, which would hold the old and the new buffer
/// at once (#7226). Iterative, because the depth of a stored instance is its
/// committer's choice.
fn encoded_size(value: &Value) -> usize {
    let mut pending = vec![value];
    let mut size: usize = 0;
    while let Some(node) = pending.pop() {
        let own = match node {
            Value::String(text) => text.len().saturating_add(2),
            Value::Array(items) => {
                pending.extend(items.iter());
                items.len().saturating_add(2)
            }
            Value::Object(fields) => {
                fields.iter().for_each(|(_, field)| pending.push(field));
                fields
                    .keys()
                    .map(|key| key.len().saturating_add(4))
                    .fold(2_usize, usize::saturating_add)
            }
            Value::Number(_) => 24,
            Value::Bool(_) | Value::Null => 5,
        };
        size = size.saturating_add(own);
    }
    size
}

/// [`ensure_served_version`] over a read whose body may still be the stored
/// text, which carries the version's own `uid`, the one its metadata names.
pub(super) fn ensure_served_read_version(
    addressed: &str,
    resp: &RawServiceResponse,
) -> Result<(), RestError> {
    match (&resp.body, &resp.meta) {
        (ReadBody::Value(body), _) => ensure_served_version(addressed, body),
        (ReadBody::RawJson(_), Some(meta)) if !meta.uid.eq_ignore_ascii_case(addressed) => Err(
            RestError::from(ApiError::NotFound(format!("version {addressed}"))),
        ),
        _ => Ok(()),
    }
}

/// The `EHR_STATUS` a write answers `return=representation` with: the version it
/// committed, the one its `ETag` names, whatever was written since.
///
/// # Errors
/// The read failures of the service.
async fn written_object(
    state: &AppState,
    ehr_id: EhrId,
    meta: &ResourceMeta,
) -> Result<Value, RestError> {
    let (vo_id, version) = version_components(&parse_version_uid(&meta.uid)?)?;
    let read = state
        .backend()
        .ehr_object_at_version(ehr_id, EhrObject::Status, VoId(vo_id), &version)
        .await?;
    Ok(read.body)
}

pub(super) fn version_components(ovid: &ObjectVersionId) -> Result<(Uuid, String), ApiError> {
    let vo = crate::overview::version_id::object_id_uuid(ovid).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "OBJECT_VERSION_ID object_id is not a UUID: {}",
            ovid.value()
        ))
    })?;
    Ok((vo, ovid.version_tree_id().value().to_owned()))
}

#[cfg(test)]
mod pool_tests {
    use std::time::Duration;

    use bytes::Bytes;
    use ferroehr::cpu_pool::probe::{ereferral_with_blob, small_delay_beside};
    use ferroehr::service::response::ReadBody;
    use http::{HeaderMap, HeaderValue, header};
    use openehr_rm::prelude::Composition;

    use super::composition::decoded_on_the_pool;
    use super::encoded_on_the_pool;
    use crate::overview::negotiate::decode::rm_value;

    /// A commit's headers and its body of one 32 MiB `DV_MULTIMEDIA`.
    fn large_commit() -> (HeaderMap, Bytes) {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        (headers, Bytes::from(ereferral_with_blob(32 * 1024 * 1024)))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_32_mib_commit_body_decodes_without_holding_small_requests() {
        let (headers, body) = large_commit();
        let (delay, took) = small_delay_beside(async move {
            decoded_on_the_pool(
                headers,
                body,
                ferroehr::config::profile::SpecProfile::Development,
            )
            .await
            .expect("the body should decode");
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(10),
            "the decode ran for {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the decode ran for {took:?}"
        );
    }

    #[test]
    fn a_decoded_commit_gives_back_its_body() {
        let (headers, body) = large_commit();
        let length = u64::try_from(body.len()).expect("the length fits");
        let mut parts = crate::api::RequestParts {
            path: indexmap::IndexMap::new(),
            query: None,
            headers,
            body,
            route: None,
            composition: crate::api::Decoded::default(),
            #[cfg(feature = "multimedia")]
            spooled: None,
        };
        let decoded =
            rm_value::<Composition>(&parts.headers, &parts.body).expect("the body should decode");
        let released = allocation_counter::measure(|| super::composition::release_body(&mut parts));
        let given_back = released.bytes_current.unsigned_abs();
        assert!(
            released.bytes_current < 0,
            "releasing the body freed no bytes"
        );
        assert!(
            given_back >= length,
            "releasing a {length}-byte body gave back {given_back} bytes"
        );
        drop(decoded);
    }

    #[test]
    fn an_encoded_answer_does_not_keep_its_value() {
        let value = expanded_read();
        let mut text = None;
        let encode = allocation_counter::measure(|| text = Some(super::encoded(value)));
        assert!(
            encode.bytes_current < 1024 * 1024,
            "the encode left {} bytes more live than its value held",
            encode.bytes_current
        );
        assert!(text.is_some_and(|t| t.is_ok_and(|t| t.len() > 32 * 1024 * 1024)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_same_decode_on_the_worker_holds_small_requests_for_its_whole_length() {
        // The control: decoded on the worker, the body holds the one worker.
        let (headers, body) = large_commit();
        let (delay, took) = small_delay_beside(async move {
            tokio::task::yield_now().await;
            rm_value::<Composition>(&headers, &body).expect("the body should decode");
        })
        .await
        .expect("the probe should finish");
        assert!(
            delay * 2 > took,
            "the inline decode should have held the worker: a small request waited {delay:?} of {took:?}"
        );
    }

    /// The value of an expanded read: the commit's composition with its blob
    /// inline again.
    fn expanded_read() -> serde_json::Value {
        serde_json::from_str(&ereferral_with_blob(32 * 1024 * 1024)).expect("the fixture is JSON")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_32_mib_expanded_answer_encodes_without_holding_small_requests() {
        let value = expanded_read();
        let (delay, took) = small_delay_beside(async move {
            let text = encoded_on_the_pool(value)
                .await
                .expect("the answer should encode");
            assert!(
                matches!(text, ReadBody::RawJson(text) if text.text_len().unwrap() > 32 * 1024 * 1024)
            );
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(10),
            "the encode ran for {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the encode ran for {took:?}"
        );
    }

    /// An expanded read's answer as canonical XML: the 32 MiB composition
    /// re-typed and written as XML.
    fn xml_answer(value: serde_json::Value) -> axum::response::Response {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/xml"));
        let resp = ferroehr::service::response::ServiceResponse {
            body: value,
            meta: None,
        };
        crate::overview::negotiate::resource::read_rm::<Composition>(&headers, &resp, "composition")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_32_mib_expanded_xml_answer_is_built_without_holding_small_requests() {
        let value = expanded_read();
        let (delay, took) = small_delay_beside(async move {
            let expanded = super::Media {
                expanded: true,
                missing: 0,
            };
            let out = super::answered(expanded, move || xml_answer(value))
                .await
                .expect("the answer should be built");
            assert!(
                out.status().is_success(),
                "the XML answer: {}",
                out.status()
            );
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(10),
            "the answer took {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the answer took {took:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_same_xml_answer_on_the_worker_holds_small_requests_for_its_whole_length() {
        // The control: built on the worker, the re-typing holds the one worker.
        let value = expanded_read();
        let (delay, took) = small_delay_beside(async move {
            tokio::task::yield_now().await;
            assert!(xml_answer(value).status().is_success());
        })
        .await
        .expect("the probe should finish");
        assert!(
            delay * 2 > took,
            "the inline answer should have held the worker: a small request waited {delay:?} of {took:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_same_encode_on_the_worker_holds_small_requests_for_its_whole_length() {
        let value = expanded_read();
        let (delay, took) = small_delay_beside(async move {
            tokio::task::yield_now().await;
            let text = serde_json::to_string(&value).expect("the answer should encode");
            assert!(text.len() > 32 * 1024 * 1024);
        })
        .await
        .expect("the probe should finish");
        assert!(
            delay * 2 > took,
            "the inline encode should have held the worker: a small request waited {delay:?} of {took:?}"
        );
    }
}
