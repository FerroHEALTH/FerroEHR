// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Simplified-Formats payload adapter (ITS-REST
//! `docs/specs/openehr/ITS-REST/docs/simplified_formats/`, STABLE).
//!
//! On a request it parses the simplified body per its media type, resolves the
//! template id from the `openehr-template-id` request header — the mechanism for
//! a simplified COMPOSITION commit, since the payload carries no
//! `archetype_details.template_id` (`Requests_and_responses.md`
//! §openehr-template-id) — and builds the typed COMPOSITION. On a response it
//! serializes a stored COMPOSITION into the negotiated form, reading its
//! template id from `archetype_details/template_id`.
//! `WebTemplate` resolution is the service's concern, reached through
//! `state.backend().web_template(..)`.
//!
//! CONTRIBUTION keeps the envelope canonical (`contribution_create.yaml`
//! §Simplified Formats); only each `versions[i].data` COMPOSITION is simplified.
//! Non-templated resources have no Simplified-Formats mapping and are rejected
//! uniformly (`guard_non_templated`).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 9): the wire boundary — one byte-to-JSON \
              step per route, consumed by the typed decode"
)]

use std::sync::Arc;

use axum::response::Response;
use bytes::Bytes;
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use openehr_its::rest::generated::ehr::NewContribution;
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::flatten::flatten_composition;
use openehr_sdt::flat::room::{MAX_ANSWER_BYTES, MAX_REPEATED_BYTES, Room};
use openehr_sdt::flat::sim::flat::{FlatText, parse_flat_within};
use openehr_sdt::flat::sim::structured::{StructuredText, parse_structured_within};
use openehr_sdt::flat::sim::{MAX_NODES, SimDocument};
use openehr_sdt::flat::webtemplate::model::WebTemplate;

use ferroehr::config::profile::SpecProfile;
use ferroehr::service::content::Content;
use ferroehr::versioning::released::ReleasedComposition;

use crate::negotiate;
use crate::negotiate::WireFormat;
use crate::overview::error::RestError;
use crate::state::AppState;

/// Reads the `openehr-template-id` request header
/// (`Requests_and_responses.md` §openehr-template-id).
///
/// HTTP header names are case-insensitive, and the deprecated
/// `openEHR-TEMPLATE_ID` spelling is accepted too. No query parameter
/// is read: the spec defines only the header.
///
/// # Errors
/// [`ApiError::BadRequest`] for a value that is no text, and for two field lines,
/// of either name, that name different templates: a body is read by one.
pub(crate) fn header_template_id(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let lines = ["openehr-template-id", "openEHR-TEMPLATE_ID"]
        .into_iter()
        .flat_map(|name| headers.get_all(name));
    let mut named: Option<&str> = None;
    for line in lines {
        let Ok(value) = line.to_str() else {
            return Err(ApiError::BadRequest(
                "the `openehr-template-id` request header holds no text".to_owned(),
            ));
        };
        if named.replace(value).is_some_and(|before| before != value) {
            return Err(ApiError::BadRequest(
                "the `openehr-template-id` request header names more than one template".to_owned(),
            ));
        }
    }
    Ok(named.map(str::to_owned))
}

/// A UTC ISO 8601 timestamp for the `ctx/time` default (Simplified Formats
/// `master04 §Context`: "defaults to the current server time (`now()`)").
fn now() -> String {
    jiff::Timestamp::now().to_string()
}

/// A server-side fault raised while converting between the canonical and
/// simplified representations. `detail` (a serde diagnostic, a missing stored
/// attribute, an unreachable branch) is server-internal, so it goes to the
/// trace record and the `500` body carries the curated opaque message
/// ([`crate::overview::error::internal_fault`]).
fn internal(detail: impl std::fmt::Display) -> RestError {
    RestError::from(crate::overview::error::internal_fault(
        "convert between the canonical and Simplified Formats",
        &detail,
    ))
}

/// The `400` for a simplified COMPOSITION commit that supplies no template id.
///
/// NOTE: `Requests_and_responses.md` §openehr-template-id says the header "MUST be used"
/// on such a commit, and `responses/400.yaml` answers a "missing required header".
fn missing_template_id() -> RestError {
    RestError::from(ApiError::BadRequest(
        "a Simplified-Format COMPOSITION commit requires the target template id \
         in the `openehr-template-id` request header (Requests_and_responses \
         §openehr-template-id)"
            .to_owned(),
    ))
}

/// A Simplified-Format **input** conversion failure: the body parsed as JSON
/// but does not conform to the target template's simplified-data-template shape
/// — well-formed-but-semantically-invalid client content → `422`
/// (`Requests_and_responses.md §HTTP status codes`, row `422`).
fn flat_input_err(e: &FlatError) -> RestError {
    // NOTE: TEMPLATE-INDEPENDENT FLAT violations are the 400 row, everything
    // template-/RM-mediated the 422 row ("could be converted to a resource",
    // `responses/{400,422}.yaml`) — no released text splits the two.
    let syntactic = matches!(
        e,
        FlatError::MalformedPath { .. }
            | FlatError::UnknownContext(_)
            | FlatError::OtherSuffixConflict(_)
            | FlatError::GivenTwice { .. }
            | FlatError::RawWithoutType { .. }
            | FlatError::TooLarge { .. }
    );
    let msg = format!(
        "Simplified-Format conversion failed: {}",
        ferroehr::error::ErrorChain::new(e)
    );
    if syntactic {
        RestError::from(ApiError::BadRequest(msg))
    } else {
        RestError::from(ApiError::Unprocessable(msg))
    }
}

/// A Simplified-Format **output** conversion failure: the server failed to
/// render its own stored canonical COMPOSITION into the requested simplified
/// form.
///
/// A composition holding content without a simplified path cannot be served in
/// the asked format at all → `406`, never a document without that content, and neither
/// can one that takes more than one answer may.
/// Anything else is a server fault → `500` (`Requests_and_responses.md §HTTP
/// status codes`, rows `406` and `500`).
fn flat_output_err(e: &FlatError) -> RestError {
    if matches!(
        e,
        FlatError::ContentWithoutPath { .. } | FlatError::TooLarge { .. }
    ) {
        return RestError::from(ApiError::NotAcceptable(e.to_string()));
    }
    internal(ferroehr::error::ErrorChain::new(e))
}

/// The Web Template of the template `template_id`, resolved by the service.
pub(crate) async fn web_template(
    state: &AppState,
    template_id: &str,
) -> Result<Arc<WebTemplate>, RestError> {
    Ok(state.backend().web_template(template_id).await?)
}

// ── COMPOSITION: request side ──────────────────────────────────────────────

/// Parse a FLAT or STRUCTURED request body into the typed COMPOSITION the
/// commit seam takes, driven by the template named in the
/// `openehr-template-id` header (#6003). FLAT and STRUCTURED text is read once
/// into the simplified tree, which builds typed RM, with no JSON value of the
/// document between them (#7295). A draft that lacks what the RM demands is
/// handed on as the canonical value the tree holds.
pub(crate) async fn composition_from_simplified(
    state: &AppState,
    headers: &HeaderMap,
    body: &Bytes,
    structured: bool,
) -> Result<Content<Composition>, RestError> {
    use openehr_sdt::flat::convert::{submitted_released_from_tree, submitted_rm_from_tree};
    use openehr_sdt::flat::sim::{flat::parse_flat_text, structured::parse_structured_text};
    let template_id = header_template_id(headers)?.ok_or_else(missing_template_id)?;
    let (conversion, form) = if structured {
        ("structured_to_rm", "STRUCTURED")
    } else {
        ("flat_to_rm", "FLAT")
    };
    ferroehr::telemetry::conversion::record(conversion);
    // The document is read after its template is known, so a name nobody stored costs no read.
    let wt = web_template(state, &template_id).await?;
    let tree = if structured {
        parse_structured_text(body)
    } else {
        parse_flat_text(body)
    }
    .map_err(|e| RestError::from(ApiError::BadRequest(format!("invalid {form} JSON: {e}"))))?;
    let tree = tree
        .inspect(warn_deprecated_suffixes)
        .map_err(|e| flat_input_err(&e))?;
    let now = now();
    let profile = state.config().spec_profile;
    let names = Room::of(MAX_REPEATED_BYTES);
    match submitted_rm_from_tree(&tree, &wt, &now) {
        Ok(built) => Ok(Content::Read(built)),
        Err(_) if crate::overview::committal::may_lack_values(headers) => {
            canonical_from_tree(&tree, &wt, &now, profile, &names)
                .map(Content::Lacking)
                .map_err(|e| flat_input_err(&e))
        }
        Err(e) if profile == SpecProfile::Stable => {
            submitted_released_from_tree(&tree, &wt, &now, &names)
                .ok()
                .and_then(|value| {
                    openehr_its::json::from_canonical_value::<ReleasedComposition>(&value).ok()
                })
                .map(|rm| Content::Released(openehr_its::json::to_canonical_value(&rm)))
                .ok_or_else(|| flat_input_err(&e))
        }
        Err(e) => Err(flat_input_err(&e)),
    }
}

/// The canonical COMPOSITION a simplified `tree` stands for, which may lack what the
/// RM demands: in the form of the current release or, under `stable`, of RM 1.1.0
/// where a template constrains what only that release defines.
///
/// # Errors
/// The refusal of the current release's build.
fn canonical_from_tree(
    tree: &SimDocument,
    wt: &WebTemplate,
    now: &str,
    profile: SpecProfile,
    names: &Room,
) -> Result<Value, FlatError> {
    use openehr_sdt::flat::convert::{
        submitted_composition_from_tree, submitted_released_from_tree,
    };
    submitted_composition_from_tree(tree, wt, now, names).or_else(|refused| match profile {
        SpecProfile::Stable => submitted_released_from_tree(tree, wt, now, names).or(Err(refused)),
        SpecProfile::Development => Err(refused),
    })
}

/// Logs each datum of a simplified body under the deprecated `|unit` suffix
/// with the preferred `|units`, by its key alone, never its value (ITS-REST
/// master05 §`DV_QUANTITY`: accepted on input, deprecated).
fn warn_deprecated_suffixes(tree: &SimDocument) {
    for key in openehr_sdt::flat::sim::flat::deprecated_suffix_keys(tree) {
        tracing::warn!(
            key = %key,
            preferred = "|units",
            "a simplified body uses the deprecated |unit suffix"
        );
    }
}

// ── COMPOSITION: response side ─────────────────────────────────────────────

/// The `406` of a stored COMPOSITION that names no template, which the RM lets
/// one do and the paths of a Simplified Format cannot do without.
fn names_no_template() -> RestError {
    RestError::from(ApiError::NotAcceptable(
        "this COMPOSITION names no template, so it has no Simplified Format; request it as \
         application/json"
            .to_owned(),
    ))
}

/// The template id a stored COMPOSITION declares
/// (`archetype_details/template_id/value`).
fn composition_template_id(comp: &Value) -> Result<String, RestError> {
    comp.pointer("/archetype_details/template_id/value")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(names_no_template)
}

/// Render a canonical-JSON COMPOSITION in the Simplified Format `format`.
pub(crate) async fn composition_simplified_response(
    state: &AppState,
    status: StatusCode,
    comp: &Value,
    format: WireFormat,
) -> Result<Response, RestError> {
    let wt = web_template(state, &composition_template_id(comp)?).await?;
    composition_simplified_response_with(status, comp, &wt, format)
}

/// [`composition_simplified_response`] with an **already-resolved** `WebTemplate`: the
/// seam for surfaces whose template is not in the ADL 1.4 store (e.g. an ADL2 example,
/// whose Web Template the `v2_4` front end built).
pub(crate) fn composition_simplified_response_with(
    status: StatusCode,
    comp: &Value,
    wt: &WebTemplate,
    format: WireFormat,
) -> Result<Response, RestError> {
    ferroehr::telemetry::conversion::record(if format == WireFormat::Structured {
        "value_to_structured"
    } else {
        "value_to_flat"
    });
    let room = Room::of(MAX_ANSWER_BYTES);
    let text = flatten_composition(comp, wt, &room)
        .and_then(|tree| room.json(&Part::simplified(&tree, format)))
        .map_err(|e| flat_output_err(&e))?;
    Ok(negotiate::body::body(
        status,
        simplified_media(format),
        text,
    ))
}

/// The media type of the Simplified Format `format`.
const fn simplified_media(format: WireFormat) -> &'static str {
    match format {
        WireFormat::Structured => negotiate::APPLICATION_WT_STRUCTURED_JSON,
        _ => negotiate::APPLICATION_WT_FLAT_JSON,
    }
}

/// A part of an answer that holds simplified COMPOSITIONs, written with no JSON document
/// of them in between.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Part<'a> {
    Value(&'a Value),
    Object(indexmap::IndexMap<&'a str, Self>),
    Array(Vec<Self>),
    Flat(FlatText<'a>),
    Structured(StructuredText<'a>),
}

impl<'a> Part<'a> {
    fn simplified(tree: &'a SimDocument, format: WireFormat) -> Self {
        match format {
            WireFormat::Structured => Self::Structured(StructuredText(tree)),
            _ => Self::Flat(FlatText(tree)),
        }
    }

    /// The members of `value`, with `part` in the place of the member `name`.
    fn with(value: &'a Value, name: &str, mut part: Option<Self>) -> Self {
        let Some(members) = value.as_object() else {
            return Self::Value(value);
        };
        let member = |(key, value): (&'a String, &'a Value)| {
            let part = if key == name { part.take() } else { None };
            (key.as_str(), part.unwrap_or(Self::Value(value)))
        };
        Self::Object(members.iter().map(member).collect())
    }
}

/// Render a stored COMPOSITION read in a Simplified Format: the stored
/// canonical text read once into typed RM and flattened from it (#6003); a
/// stored body the strict reader does not read (a `553|incomplete|` commit's)
/// is flattened from its canonical-JSON value.
pub(crate) async fn composition_simplified_read(
    state: &AppState,
    status: StatusCode,
    read: ferroehr::service::response::ReadBody,
    format: WireFormat,
) -> Result<Response, RestError> {
    use ferroehr::service::response::ReadBody;
    let value = match read {
        ReadBody::RawJson(text) => {
            let bytes = text.bytes().map_err(internal)?;
            // NOTE: a stored body the strict reader refuses is a `553|incomplete|` commit's, read as its value.
            if let Ok(typed) = openehr_its::json::from_canonical_slice::<Composition>(bytes) {
                return composition_simplified_typed(state, status, &typed, format).await;
            }
            ferroehr::telemetry::conversion::record("stored_text_to_value");
            serde_json::from_slice::<Value>(bytes)
                .map_err(|e| internal(format!("re-parse the stored composition body: {e}")))?
        }
        ReadBody::Value(value) => value,
    };
    composition_simplified_response(state, status, &value, format).await
}

/// Render a typed COMPOSITION as a FLAT or STRUCTURED response, flattened
/// from typed RM with no canonical-JSON value.
pub(crate) async fn composition_simplified_typed(
    state: &AppState,
    status: StatusCode,
    comp: &Composition,
    format: WireFormat,
) -> Result<Response, RestError> {
    let template_id = composition_typed_template_id(comp)?;
    let wt = web_template(state, template_id).await?;
    let (text, media) = simplified_text(comp, &wt, format)?;
    Ok(negotiate::body::body(status, media, text))
}

/// The `archetype_details/template_id` of a typed COMPOSITION.
pub(crate) fn composition_typed_template_id(comp: &Composition) -> Result<&str, RestError> {
    comp.archetype_details
        .as_ref()
        .and_then(|ad| ad.template_id.as_ref())
        .map(|t| t.value.as_str())
        .ok_or_else(names_no_template)
}

/// A typed COMPOSITION as FLAT or STRUCTURED text flattened with `wt`, and
/// the text's media type.
pub(crate) fn simplified_text(
    comp: &Composition,
    wt: &WebTemplate,
    format: WireFormat,
) -> Result<(String, &'static str), RestError> {
    let written = if format == WireFormat::Structured {
        ferroehr::telemetry::conversion::record("rm_to_structured_text");
        openehr_sdt::flat::convert::rm_to_structured_text(comp, wt)
    } else {
        ferroehr::telemetry::conversion::record("rm_to_flat_text");
        openehr_sdt::flat::convert::rm_to_flat_text(comp, wt)
    };
    let text = written.map_err(|e| flat_output_err(&e))?;
    Ok((text, simplified_media(format)))
}

// ── CONTRIBUTION: envelope canonical, inner payload simplified ─────────────

// NOTE: master05-rm_mapping §scope maps only COMPOSITION (master02
// §Relationship to Other Specifications), so only COMPOSITION inner payloads
// are simplifiable — others refuse (create `422`; get `406` naming COMPOSITION).

/// Convert a simplified CONTRIBUTION request into a canonical envelope: the
/// envelope stays canonical JSON and reads as the generated
/// `NewContribution<Value>`; each present `versions[i].data` is rebuilt from the
/// simplified `format` into a canonical COMPOSITION using the
/// `openehr-template-id` header. A version with no `data` is a logical deletion
/// (RM common master06 §Logical Deletion) and passes through. Missing header →
/// `422`.
pub(crate) async fn contribution_from_simplified(
    state: &AppState,
    headers: &HeaderMap,
    body: &Bytes,
    format: WireFormat,
) -> Result<Value, RestError> {
    negotiate::decode::refuse_repeated_names(body)?;
    let template_id = header_template_id(headers)?.ok_or_else(missing_template_id)?;
    let mut envelope: NewContribution<Value> = serde_json::from_slice(body).map_err(|e| {
        RestError::from(ApiError::BadRequest(format!(
            "invalid CONTRIBUTION envelope: {e}"
        )))
    })?;
    let wt = web_template(state, &template_id).await?;
    let now = now();
    let profile = state.config().spec_profile;
    let (nodes, names) = (Room::of(MAX_NODES), Room::of(MAX_REPEATED_BYTES));
    for data in envelope.versions.iter_mut().filter_map(|v| v.data.as_mut()) {
        let tree = match format {
            WireFormat::Flat => {
                let map = data.as_object().ok_or_else(|| {
                    RestError::from(ApiError::Unprocessable(
                        "a FLAT CONTRIBUTION versions[].data must be a JSON object".to_owned(),
                    ))
                })?;
                parse_flat_within(map, &nodes)
            }
            WireFormat::Structured => parse_structured_within(&*data, &nodes),
            _ => return Err(internal("a canonical format in the CONTRIBUTION converter")),
        };
        *data = tree
            .and_then(|tree| canonical_from_tree(&tree, &wt, &now, profile, &names))
            .map_err(|e| flat_input_err(&e))?;
    }
    // The data moves into the encoded envelope: a copy of it would take as much again.
    let versions = envelope.versions.iter_mut();
    let built: Vec<_> = versions.map(|v| v.data.take()).collect();
    let mut encoded = serde_json::to_value(&envelope).map_err(internal)?;
    let versions = encoded.get_mut("versions").and_then(Value::as_array_mut);
    for (version, data) in versions.into_iter().flatten().zip(built) {
        if let (Some(version), Some(data)) = (version.as_object_mut(), data) {
            version.insert("data".to_owned(), data);
        }
    }
    Ok(encoded)
}

/// Render a stored CONTRIBUTION body in a simplified `format`: the envelope
/// stays canonical JSON; each present `versions[i].data` COMPOSITION is
/// serialized into the simplified form. A present non-COMPOSITION inner payload
/// → `406` naming COMPOSITION as the only simplifiable kind.
pub(crate) async fn contribution_to_simplified(
    state: &AppState,
    status: StatusCode,
    body: &Value,
    format: WireFormat,
) -> Result<Response, RestError> {
    let mut templates = Vec::new();
    for version in versions_of(body) {
        // An OBJECT_REF version (unresolved) has no inner payload.
        let Some(data) = version.get("data") else {
            templates.push(None);
            continue;
        };
        if data.pointer("/_type").and_then(Value::as_str) != Some("COMPOSITION") {
            return Err(RestError::from(ApiError::NotAcceptable(
                "only COMPOSITION version payloads can be serialized in a Simplified \
                 Format; request application/json for this CONTRIBUTION"
                    .to_owned(),
            )));
        }
        templates.push(Some(
            web_template(state, &composition_template_id(data)?).await?,
        ));
    }
    let text = contribution_text(body, &templates, format, &Room::of(MAX_ANSWER_BYTES))
        .map_err(|e| flat_output_err(&e))?;
    Ok(negotiate::body::body(
        status,
        simplified_media(format),
        text,
    ))
}

/// The versions the CONTRIBUTION `body` lists.
fn versions_of(body: &Value) -> &[Value] {
    let versions = body.get("versions").and_then(Value::as_array);
    versions.map_or_default(Vec::as_slice)
}

/// The text of the CONTRIBUTION `body` with the data of each version that has one of
/// `templates` in the simplified `format`. All of them share `room`.
fn contribution_text(
    body: &Value,
    templates: &[Option<Arc<WebTemplate>>],
    format: WireFormat,
    room: &Room,
) -> Result<String, FlatError> {
    let flattened = |(version, wt): (&Value, &Option<Arc<WebTemplate>>)| {
        let data = version.get("data").zip(wt.as_deref());
        data.map(|(data, wt)| flatten_composition(data, wt, room))
            .transpose()
    };
    let trees = versions_of(body).iter().zip(templates).map(flattened);
    let trees = trees.collect::<Result<Vec<_>, _>>()?;
    let versions = versions_of(body).iter().zip(&trees).map(|(version, tree)| {
        let data = tree.as_ref().map(|tree| Part::simplified(tree, format));
        Part::with(version, "data", data)
    });
    let versions = Part::Array(versions.collect());
    room.json(&Part::with(body, "versions", Some(versions)))
}

// ── Non-templated resources: uniform reject ────────────────────────────────

/// Refuses Simplified Formats negotiation on a resource with no Simplified
/// Formats mapping (EHR, `EHR_STATUS`, FOLDER and the demographic PARTY
/// types): `415` for a simplified `Content-Type`, `406` for an `Accept` that
/// canonical JSON or XML cannot satisfy.
///
/// NOTE: `ITS-REST/docs/simplified_formats/master05-rm_mapping.adoc` maps only
/// COMPOSITION and its contents, so these resources have no simplified form.
pub(crate) fn guard_non_templated(headers: &HeaderMap) -> Result<(), RestError> {
    if let Some(WireFormat::Flat | WireFormat::Structured | WireFormat::WebTemplate) =
        negotiate::content_type_format(headers)
    {
        return Err(RestError::from(ApiError::UnsupportedMediaType(
            "Simplified Formats are not defined for this resource; supported request \
             Content-Type: application/json, application/xml"
                .to_owned(),
        )));
    }
    Ok(negotiate::require_acceptable(
        headers,
        negotiate::CANONICAL,
    )?)
}

/// Whether the request body arrived in a simplified data-instance format
/// (`application/openehr.wt.flat+json` / `…structured+json`) — used by callers
/// that must resolve the template id from the header rather than the canonical
/// payload (e.g. the authz PEP's composition-template extraction).
pub(crate) fn is_simplified_body(headers: &HeaderMap) -> bool {
    matches!(
        negotiate::content_type_format(headers),
        Some(WireFormat::Flat | WireFormat::Structured)
    )
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse;
    use http::{HeaderMap, HeaderValue, StatusCode, header};

    use std::sync::Arc;

    use openehr_sdt::flat::convert::{composition_to_flat, composition_to_structured};
    use openehr_sdt::flat::error::FlatError;
    use openehr_sdt::flat::room::Room;
    use serde_json::json;

    use super::{
        contribution_text, flat_input_err, flat_output_err, guard_non_templated, header_template_id,
    };
    use crate::negotiate::WireFormat;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    /// The versions of one CONTRIBUTION share one limit, and the rest of the envelope is
    /// written as it is stored.
    #[test]
    fn the_versions_of_a_contribution_share_one_limit() {
        let xml = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt"
        ))
        .unwrap();
        let opt = openehr_its::opt14::from_xml(&xml).unwrap();
        let wt =
            Arc::new(openehr_sdt::flat::webtemplate::builder::build_web_template(&opt).unwrap());
        let link = json!({
            "_type": "LINK",
            "meaning": {"_type": "DV_TEXT", "value": "m"},
            "type": {"_type": "DV_TEXT", "value": "t"},
            "target": {"_type": "DV_EHR_URI", "value": "ehr:/x"},
        });
        let data = json!({"_type": "COMPOSITION", "links": vec![link; 40]});
        let version = json!({"lifecycle_state": "s", "data": data, "last": 1});
        let reference = json!({"_type": "OBJECT_REF", "type": "VERSION"});
        let body = json!({
            "uid": {"value": "u"},
            "versions": [&version, &reference, &version, &version],
            "audit": {"system_id": "s"},
        });
        let templates = [Some(Arc::clone(&wt)), None, Some(Arc::clone(&wt)), Some(wt)];
        for format in [WireFormat::Flat, WireFormat::Structured] {
            let text = |limit| contribution_text(&body, &templates, format, &Room::of(limit));
            let whole = text(usize::MAX).unwrap();
            let read: serde_json::Value = serde_json::from_str(&whole).unwrap();
            let form = |wt| match format {
                WireFormat::Flat => composition_to_flat(&data, wt).map(serde_json::Value::Object),
                _ => composition_to_structured(&data, wt),
            };
            let mut expected = body.clone();
            for at in [0, 2, 3] {
                expected["versions"][at]["data"] = form(templates[0].as_ref().unwrap()).unwrap();
            }
            assert_eq!(read, expected);
            // One version fits in half of it, and three do not.
            let refused = text(usize::midpoint(0, whole.len()));
            assert!(matches!(refused, Err(FlatError::TooLarge { .. })));
            let status = flat_output_err(&refused.unwrap_err())
                .into_response()
                .status();
            assert_eq!(status, StatusCode::NOT_ACCEPTABLE);
        }
    }

    /// An input conversion failure is client data → `422` (`Requests_and_responses`
    /// §HTTP status codes).
    #[test]
    fn input_conversion_failure_maps_to_422() {
        let e = FlatError::Conversion("bad leaf".to_owned());
        let status = flat_input_err(&e).into_response().status();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// A value on an ELEMENT with value alternatives is client data → `422`,
    /// and the problem names the key and the alternatives (#5768).
    #[test]
    fn value_without_input_maps_to_422_naming_the_alternatives() {
        let e = FlatError::ValueWithoutInput {
            path: "encounter/demonstration:0/any_event/heading1:0/choice:0".to_owned(),
            rm_type: "ELEMENT".to_owned(),
            alternatives: vec!["quantity_value".to_owned(), "coded_text_value".to_owned()],
        };
        let message = e.to_string();
        assert!(message.contains("heading1:0/choice"), "{message}");
        assert!(
            message.contains("quantity_value, coded_text_value"),
            "{message}"
        );
        let status = flat_input_err(&e).into_response().status();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// An output conversion failure (rendering stored server data) stays `500`.
    #[test]
    fn output_conversion_failure_stays_500() {
        let e = FlatError::Conversion("bad leaf".to_owned());
        let status = flat_output_err(&e).into_response().status();
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// A composition no simplified document can hold is `406`, the format the
    /// client asked for being what fails (`Requests_and_responses` §HTTP status
    /// codes); the problem says where the content stands.
    #[test]
    fn content_without_a_path_maps_to_406() {
        let e = FlatError::ContentWithoutPath {
            paths: vec!["/context/other_context/items[3]".to_owned()],
            template_id: "Report".to_owned(),
        };
        let said = e.to_string();
        for part in ["/context/other_context/items[3]", "application/json"] {
            assert!(said.contains(part), "{said}");
        }
        let status = flat_output_err(&e).into_response().status();
        assert_eq!(status, StatusCode::NOT_ACCEPTABLE);
    }

    /// The template id is read from the `openehr-template-id` header
    /// (case-insensitive) — never a query parameter (`Requests_and_responses`
    /// §openehr-template-id).
    #[test]
    fn template_id_from_header_case_insensitive() {
        assert_eq!(
            header_template_id(&headers(&[("openehr-template-id", "T1")]))
                .unwrap()
                .as_deref(),
            Some("T1")
        );
        assert_eq!(
            header_template_id(&headers(&[("OPENEHR-TEMPLATE-ID", "T2")]))
                .unwrap()
                .as_deref(),
            Some("T2")
        );
        assert!(header_template_id(&HeaderMap::new()).unwrap().is_none());
    }

    /// A body is read by one template: two that differ, or one that is no text,
    /// are refused, and the same one twice is one.
    #[test]
    fn a_template_id_header_names_one_template() {
        let lines = |values: &[&[u8]]| {
            let mut h = HeaderMap::new();
            for value in values {
                h.append(
                    "openehr-template-id",
                    HeaderValue::from_bytes(value).unwrap(),
                );
            }
            header_template_id(&h)
        };
        assert_eq!(lines(&[b"T1", b"T1"]).unwrap().as_deref(), Some("T1"));
        for refused in [&[&b"T1"[..], b"T2"][..], &[b"T\xff"]] {
            assert!(matches!(
                lines(refused),
                Err(super::ApiError::BadRequest(_))
            ));
        }
    }

    /// A simplified `Content-Type` on a non-templated resource → `415`; a
    /// simplified `Accept` → `406`; canonical requests pass.
    #[test]
    fn guard_non_templated_rejects_simplified() {
        assert_eq!(
            guard_non_templated(&headers(&[(
                "content-type",
                "application/openehr.wt.flat+json"
            )]))
            .unwrap_err()
            .status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            guard_non_templated(&headers(&[(
                "accept",
                "application/openehr.wt.structured+json"
            )]))
            .unwrap_err()
            .status(),
            StatusCode::NOT_ACCEPTABLE
        );
        assert!(guard_non_templated(&headers(&[("content-type", "application/json")])).is_ok());
        assert!(guard_non_templated(&headers(&[("accept", "application/xml")])).is_ok());
        for refused in ["text/csv", "application/xml; version=3"] {
            assert_eq!(
                guard_non_templated(&headers(&[("accept", refused)]))
                    .unwrap_err()
                    .status(),
                StatusCode::NOT_ACCEPTABLE,
                "{refused} is refused before anything is stored (Resources.md §XML Format)"
            );
        }
    }
}
