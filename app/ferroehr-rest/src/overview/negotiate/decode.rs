// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Request body decoders: the `Content-Type` gate and the typed reads of a
//! JSON, canonical-RM or plain-text body (ITS-REST `Resources.md` §Data
//! representation).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 9): the wire boundary — one byte-to-JSON \
              step per route, consumed by the typed decode"
)]

use bytes::Bytes;
use ferroehr::versioning::envelope::ContributionText;
use http::{HeaderMap, header};
use openehr_its::json::JsonParseError;
use openehr_its::rest::runtime::ApiError;
use openehr_its::xml::runtime::FromXml;
use serde::de::DeserializeOwned;

use super::{
    WireFormat, classify_media, content_type_format, header_str, media_token,
    require_known_xml_lineage,
};
use crate::overview::committal::may_lack_values;
use ferroehr::config::profile::SpecProfile;
use ferroehr::service::content::Content;
use ferroehr::telemetry::stage::Stage;

/// Decode a required JSON body into a `serde_json::Value`.
///
/// # Errors
/// [`ApiError::UnsupportedMediaType`] if the `Content-Type` is not JSON;
/// [`ApiError::BadRequest`] if the bytes are not valid JSON.
pub(crate) fn json_value(headers: &HeaderMap, body: &Bytes) -> Result<serde_json::Value, ApiError> {
    let _stage = super::off_the_pool(Stage::Decode);
    require_json(headers)?;
    parse_json(body)
}

/// The text of a CONTRIBUTION commit body, which the service reads once.
///
/// It also refuses a member name written twice at any depth
/// ([`refuse_repeated_names`]).
///
/// # Errors
/// As [`json_value`], and [`ApiError::BadRequest`] for a repeated member
/// name.
pub(crate) fn contribution_text(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<ContributionText, ApiError> {
    let _stage = super::off_the_pool(Stage::Decode);
    require_json(headers)?;
    if let Ok(text) = std::str::from_utf8(body)
        && let Ok(found) = openehr_its::json::scan_keys(text)
    {
        refused_repeat(found.repeated)?;
        if !found.undeclared {
            return Ok(text.to_owned().into());
        }
    }
    parse_json(body).map(Into::into)
}

/// Refuses a JSON body in which an object writes a member name twice, at any
/// depth.
///
/// NOTE: RFC 8259 §4 leaves the behaviour on a repeated name "unpredictable" and RFC 8785 §3.1
/// (I-JSON, RFC 7493 §2.3) forbids one, so the body "could not be parsed or is invalid" (400).
///
/// # Errors
/// [`ApiError::BadRequest`] naming the repeated member and the path to its
/// object.
pub(crate) fn refuse_repeated_names(body: &Bytes) -> Result<(), ApiError> {
    match std::str::from_utf8(body).map(openehr_its::json::scan_keys) {
        Ok(Ok(found)) => refused_repeat(found.repeated),
        _ => Ok(()),
    }
}

/// The 400 of a repeated member name the scan found.
fn refused_repeat(repeated: Option<JsonParseError>) -> Result<(), ApiError> {
    repeated.map_or(Ok(()), |repeated| {
        Err(ApiError::BadRequest(format!(
            "invalid canonical JSON body: {repeated}"
        )))
    })
}

/// Decode a required JSON body into the typed DTO `T`, strictly, with a
/// refusal that names the offending member by its JSON path.
///
/// A member the schema does not define, or one of the wrong JSON type, is
/// refused and named by its JSON path (`[0].value`).
///
/// The `ITEM_TAG` PUT (`schemas/common/UpdateItemTag.yaml`: required `key`,
/// optional `value`/`target_path`, `additionalProperties: false`) decodes a
/// `Vec` of its DTO here. The ITS-REST docs text is silent on that body's
/// member set, and where the docs text is silent the released OAS grounds the
/// expectation: the release presents its OAS files as its computable
/// specification artifacts (ITS-REST overview `Specifications.md`:
/// "Specifications can be downloaded as YAML files in OpenAPI Specification
/// 3.0 format").
///
/// # Errors
/// [`ApiError::UnsupportedMediaType`] if the `Content-Type` is not JSON;
/// [`ApiError::BadRequest`] if the bytes do not decode as `T`.
pub(crate) fn typed_json<T: DeserializeOwned>(
    headers: &HeaderMap,
    body: &Bytes,
    what: &str,
) -> Result<T, ApiError> {
    let _stage = super::off_the_pool(Stage::Decode);
    require_json(headers)?;
    ferroehr::telemetry::conversion::record("text_to_dto");
    let mut de = serde_json::Deserializer::from_slice(body);
    serde_path_to_error::deserialize::<_, T>(&mut de).map_err(|e| {
        let path = e.path().to_string();
        let inner = e.into_inner();
        if path == "." {
            ApiError::BadRequest(format!("invalid {what}: {inner}"))
        } else {
            ApiError::BadRequest(format!("invalid {what} at {path}: {inner}"))
        }
    })
}

/// Decode a plain-text body (e.g. a stored-query YAML document).
pub(crate) fn text_body(body: &Bytes) -> Result<String, ApiError> {
    String::from_utf8(body.to_vec())
        .map_err(|e| ApiError::BadRequest(format!("body is not UTF-8: {e}")))
}

/// Decode an RM-typed body from canonical JSON or XML into the concrete
/// `openehr-rm` type `T` — the typed commit seam.
///
/// **Both branches are typed.** The JSON branch reads through
/// `openehr_its::json::from_canonical_json`, whose emitted `Deserialize` impls
/// ARE the strict canonical reader: an undeclared key, a repeated key, an
/// absent mandatory attribute, a present-but-wrong `_type`, an empty `1..*`
/// list and a malformed identifier are all refused there, path-named. A
/// refused body the published ITS-JSON schema refuses too could not be parsed
/// (**400**, ITS-REST `responses/400.yaml`); one the schema admits parses and
/// breaks an RM rule, such as a mandatory member ITS-JSON leaves optional
/// (**422**, `responses/422.yaml`, [`ferroehr::error::its_json_admits`]).
///
/// # Errors
/// [`ApiError::BadRequest`] if the body cannot be parsed in the declared
/// format; [`ApiError::Unprocessable`] for canonical JSON the ITS-JSON schema
/// admits and the RM refuses; [`ApiError::UnsupportedMediaType`] for any `Content-Type` other than
/// canonical JSON or XML (a Simplified-Formats or unknown type on a canonical
/// RM endpoint, Resources.md §Simplified Formats MUST), and for canonical XML
/// declared in an unrecognized ITS-XML lineage (see
/// [`require_known_xml_lineage`]).
pub(crate) fn rm_value<T>(headers: &HeaderMap, body: &Bytes) -> Result<T, ApiError>
where
    T: FromXml + DeserializeOwned,
{
    let _stage = super::off_the_pool(Stage::Decode);
    let _sender = openehr_base::omission::from_sender();
    match content_type_format(headers) {
        Some(WireFormat::CanonicalJson) => {
            let json = std::str::from_utf8(body)
                .map_err(|e| ApiError::BadRequest(format!("body is not UTF-8: {e}")))?;
            openehr_its::json::from_canonical_json::<T>(json)
                .map_err(|e| canonical_json_refusal(json, &e))
        }
        Some(WireFormat::CanonicalXml) => {
            require_known_xml_lineage(headers)?;
            let xml = std::str::from_utf8(body)
                .map_err(|e| ApiError::BadRequest(format!("body is not UTF-8: {e}")))?;
            openehr_its::xml::runtime::from_xml(xml)
                .map_err(|e| ApiError::BadRequest(format!("invalid canonical XML body: {e}")))
        }
        _ => Err(ApiError::UnsupportedMediaType(format!(
            "this operation accepts application/json or application/xml only, got {}",
            header_str(headers, header::CONTENT_TYPE).unwrap_or("<none>")
        ))),
    }
}

/// Decode an RM-typed body as [`rm_value`] does, and hand on the value of a
/// draft that lacks a mandatory value ([`draft`]).
///
/// The canonical XML of such a draft stays refused: the published schema
/// demands the same values.
///
/// # Errors
/// As [`rm_value`].
pub(crate) fn rm_content<T>(
    headers: &HeaderMap,
    body: &Bytes,
    rm_type: &str,
) -> Result<Content<T>, ApiError>
where
    T: FromXml + DeserializeOwned,
{
    rm_value::<T>(headers, body)
        .map(Content::Read)
        .or_else(|refused| {
            draft(headers, body, rm_type)
                .map(Content::Lacking)
                .ok_or(refused)
        })
}

/// Decode a body as [`rm_content`] does, `R` being the class `T` of the
/// released RM generation.
///
/// Under the `stable` profile a body that only `R` reads is content of that
/// release and is handed on as its canonical value; under `development` it is
/// refused with the release named.
///
/// # Errors
/// As [`rm_content`], worded by the classes of the active release.
pub(crate) fn rm_content_of_profile<T, R>(
    headers: &HeaderMap,
    body: &Bytes,
    rm_type: &str,
    profile: SpecProfile,
) -> Result<Content<T>, ApiError>
where
    T: FromXml + DeserializeOwned,
    R: FromXml + DeserializeOwned + serde::Serialize,
{
    let refused = match rm_value::<T>(headers, body) {
        Ok(rm) => return Ok(Content::Read(rm)),
        Err(refused) => refused,
    };
    let refused = match (rm_value::<R>(headers, body), profile) {
        (Ok(rm), SpecProfile::Stable) => {
            return Ok(Content::Released(openehr_its::json::to_canonical_value(
                &rm,
            )));
        }
        (Ok(_), SpecProfile::Development) => {
            let named = |said: String| {
                let release = profile.refuses_release(SpecProfile::Stable.rm());
                format!("{said}; {release}")
            };
            match refused {
                ApiError::BadRequest(said) => ApiError::BadRequest(named(said)),
                ApiError::Unprocessable(said) => ApiError::Unprocessable(named(said)),
                other => other,
            }
        }
        (Err(released), SpecProfile::Stable) => released,
        (Err(_), SpecProfile::Development) => refused,
    };
    draft(headers, body, rm_type)
        .map(Content::Lacking)
        .ok_or(refused)
}

/// The JSON value of a `body` the strict reader refuses, when its headers state
/// a lifecycle state that lets it lack mandatory values and it is an `rm_type`.
///
/// The service then refuses what is wrong in it and admits what is missing (RM
/// common master06 §Incomplete Content), as it does for a CONTRIBUTION.
pub(crate) fn draft(headers: &HeaderMap, body: &Bytes, rm_type: &str) -> Option<serde_json::Value> {
    let json = content_type_format(headers) == Some(WireFormat::CanonicalJson);
    if !json || !may_lack_values(headers) || refuse_repeated_names(body).is_err() {
        return None;
    }
    // NOTE: a body that is no canonical JSON is no draft either; the strict reader words its refusal.
    let value = parse_json(body).ok()?;
    let names = value.get("_type").is_none_or(|named| named == rm_type);
    (value.is_object() && names).then_some(value)
}

/// The refusal of a canonical-JSON body the strict typed reader could not
/// decode: `422` when it parses, writes no member name twice and the ITS-JSON
/// schema admits it, else `400`.
pub(crate) fn canonical_json_refusal(json: &str, error: &JsonParseError) -> ApiError {
    // NOTE: our own design (#5997), a document past the nesting limit cannot be read at all.
    if error.is_too_deep() {
        return ApiError::BadRequest(format!("invalid canonical JSON body: {error}"));
    }
    // The value read next keeps one member of a repeated name and hides the other.
    if let Ok(found) = openehr_its::json::scan_keys(json)
        && let Err(repeated) = refused_repeat(found.repeated)
    {
        return repeated;
    }
    let admitted = serde_json::from_str::<serde_json::Value>(json)
        .is_ok_and(|value| ferroehr::error::its_json_admits(&value));
    if admitted {
        ApiError::Unprocessable(format!("content does not satisfy the RM: {error}"))
    } else {
        ApiError::BadRequest(format!("invalid canonical JSON body: {error}"))
    }
}

/// [`rm_content`] of an optional body (empty → `None`).
///
/// # Errors
/// As [`rm_content`], for a non-empty body.
pub(crate) fn optional_rm_content<T>(
    headers: &HeaderMap,
    body: &Bytes,
    rm_type: &str,
) -> Result<Option<Content<T>>, ApiError>
where
    T: FromXml + DeserializeOwned,
{
    if body.is_empty() {
        return Ok(None);
    }
    rm_content(headers, body, rm_type).map(Some)
}

/// A JSON-only write op accepts only canonical JSON on the wire.
fn require_json(headers: &HeaderMap) -> Result<(), ApiError> {
    match content_type_format(headers) {
        Some(WireFormat::CanonicalJson) => Ok(()),
        _ => Err(ApiError::UnsupportedMediaType(format!(
            "this operation accepts application/json only, got {}",
            header_str(headers, header::CONTENT_TYPE).unwrap_or("<none>")
        ))),
    }
}

/// Refuse a request whose `Content-Type` DECLARES a media type outside
/// `allowed`. `expected` names the accepted type(s) in the error message.
///
/// An ABSENT `Content-Type` is accepted: `Resources.md` §XML Format and §JSON
/// Format both make the header a client MAY ("A client MAY use the header
/// `Content-Type: application/xml` in the requests to specify the XML payload
/// format"), so its absence declares nothing to refuse and the operation's own
/// single body type applies.
///
/// # Errors
/// [`ApiError::UnsupportedMediaType`] when the declared media type is not one
/// of `allowed` (`Resources.md` §XML Format: "If the service cannot process
/// the request payload as XML format, it MUST respond with HTTP status code
/// `415 Unsupported Media Type`" — and the symmetric §JSON Format sentence).
pub(crate) fn require_content_type(
    headers: &HeaderMap,
    allowed: &[WireFormat],
    expected: &str,
) -> Result<(), ApiError> {
    let Some(declared) = header_str(headers, header::CONTENT_TYPE) else {
        return Ok(());
    };
    match classify_media(media_token(declared)) {
        Some(fmt) if allowed.contains(&fmt) => Ok(()),
        _ => Err(ApiError::UnsupportedMediaType(format!(
            "this operation accepts {expected} only, got {declared}"
        ))),
    }
}

/// Refuse a request whose `Content-Type` DECLARES a media type other than
/// `text/plain` — the single body type of the ADL2 template upload
/// (`docs/specs/openehr/ITS-REST/specifications/operations/
/// definition_template_adl2_upload.yaml` declares `text/plain` as the only
/// request content type). The mirror of [`require_content_type`] for the one
/// route whose body type is outside the [`WireFormat`] vocabulary; an ABSENT
/// `Content-Type` is accepted for the same Resources.md client-MAY reason.
///
/// # Errors
/// [`ApiError::UnsupportedMediaType`] when the declared media type is not
/// `text/plain` (`Resources.md` §format rules: a payload the service cannot
/// process as the operation's format "MUST respond with HTTP status code
/// `415 Unsupported Media Type`").
pub(crate) fn require_text_plain(headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(declared) = header_str(headers, header::CONTENT_TYPE) else {
        return Ok(());
    };
    if media_token(declared).eq_ignore_ascii_case("text/plain") {
        return Ok(());
    }
    Err(ApiError::UnsupportedMediaType(format!(
        "this operation accepts text/plain only, got {declared}"
    )))
}

fn parse_json(body: &Bytes) -> Result<serde_json::Value, ApiError> {
    ferroehr::telemetry::conversion::record("text_to_value");
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("invalid JSON body: {e}")))?;
    // The strict reader at the door: a wire key the RM class does not declare
    // is a refusal, and a document the reader cannot READ never converts — so
    // it is a `400`, not the convertible-but-semantically-invalid `422`
    // (ITS-REST overview `Requests_and_responses.md` §HTTP status codes: 400 =
    // content that "could not be parsed or is invalid"; 422 = "well-formed but
    // was unable to be followed due to semantic errors").
    openehr_its::json::reject_undeclared_keys(&value)
        .map_err(|e| ApiError::BadRequest(format!("invalid canonical JSON body: {e}")))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;
    use openehr_its::xml::runtime::Namespace;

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

    #[test]
    fn json_body_decodes() {
        let h = headers(&[("content-type", "application/json")]);
        let v = json_value(&h, &Bytes::from_static(br#"{"a":1}"#)).expect("json");
        assert_eq!(v, serde_json::json!({"a": 1}));
    }

    /// The CONTRIBUTION door refuses what the value door refuses, in its
    /// words, and hands on the text of a body it admits as it arrived.
    #[test]
    fn the_contribution_door_is_the_value_door() {
        let h = headers(&[("content-type", "application/json")]);
        let refused: [&[u8]; 5] = [
            br#"{"versions":[{"data":{"_type":"DV_TEXT","value":"x","wrong":1}}]}"#,
            br#"{"_type":"CONTRIBUTION","wrong":1}"#,
            br#"{"versions":["#,
            b"{\"a\":\"\xff\"}",
            br"{} {}",
        ];
        for body in refused {
            let body = Bytes::from_static(body);
            let (Err(ApiError::BadRequest(value)), Err(ApiError::BadRequest(text))) =
                (json_value(&h, &body), contribution_text(&h, &body))
            else {
                panic!("both doors refuse {body:?} as a 400");
            };
            assert_eq!(text, value);
        }
        for (body, path) in [
            (
                &br#"{"versions":[],"versions":[]}"#[..],
                "duplicate field `versions`",
            ),
            (
                &br#"{"versions":[{"data":{"_type":"COMPOSITION","name":1,"name":2}}]}"#[..],
                "duplicate field `name` (at $.versions[0].data)",
            ),
            (
                &br#"{"audit":{"committer":{"name":"a","name":"b"}}}"#[..],
                ".audit.committer",
            ),
        ] {
            let body = Bytes::copy_from_slice(body);
            assert!(
                json_value(&h, &body).is_ok(),
                "a parsed value hides the repeat"
            );
            match contribution_text(&h, &body) {
                Err(ApiError::BadRequest(text)) => assert!(text.contains(path), "{text}"),
                other => panic!("a repeated member name is a 400, got {other:?}"),
            }
            assert!(matches!(
                refuse_repeated_names(&body),
                Err(ApiError::BadRequest(_))
            ));
        }
        let admitted = Bytes::from_static(br#"{ "versions" : [ { "data" : { "n" : 1.50 } } ] }"#);
        let text = contribution_text(&h, &admitted).expect("admitted");
        assert_eq!(
            format!("{text:?}"),
            format!(
                "{:?}",
                ContributionText::from(String::from_utf8(admitted.to_vec()).unwrap())
            )
        );
        let xml = headers(&[("content-type", "application/xml")]);
        assert!(matches!(
            contribution_text(&xml, &admitted),
            Err(ApiError::UnsupportedMediaType(_))
        ));
    }

    #[test]
    fn xml_content_type_rejected_for_json_only_op() {
        let h = headers(&[("content-type", "application/xml")]);
        let err = json_value(&h, &Bytes::from_static(b"<x/>")).expect_err("reject");
        assert!(
            matches!(err, ApiError::UnsupportedMediaType(_)),
            "got {err:?}"
        );
    }

    /// `Resources.md` §XML Format: a request payload the service cannot
    /// process as XML MUST be answered `415`; the header itself is a client
    /// MAY, so an absent `Content-Type` is not a refusal.
    #[test]
    fn require_content_type_refuses_only_a_declared_foreign_type() {
        let xml_only = &[WireFormat::CanonicalXml];
        assert!(
            require_content_type(&HeaderMap::new(), xml_only, "application/xml").is_ok(),
            "an absent Content-Type declares nothing to refuse (Resources.md \
             §XML Format: a client MAY use the header)"
        );
        for accepted in [
            "application/xml",
            "text/xml",
            "application/xml; charset=utf-8",
        ] {
            assert!(
                require_content_type(
                    &headers(&[("content-type", accepted)]),
                    xml_only,
                    "application/xml"
                )
                .is_ok(),
                "{accepted} is the XML payload format"
            );
        }
        for refused in [
            "application/json",
            "text/plain",
            "application/openehr.wt+json",
        ] {
            let err = require_content_type(
                &headers(&[("content-type", refused)]),
                xml_only,
                "application/xml",
            )
            .expect_err("refused");
            assert!(
                matches!(err, ApiError::UnsupportedMediaType(_)),
                "Resources.md §XML Format: a payload the service cannot process as \
                 XML MUST be 415, got {err:?} for {refused}"
            );
        }
    }

    /// The `text/plain` mirror of [`require_content_type`] for the ADL2
    /// upload: absent header accepted (client MAY), parameters ignored,
    /// any other declared type → `415` (Resources.md §format rules).
    #[test]
    fn require_text_plain_refuses_only_a_declared_foreign_type() {
        assert!(
            require_text_plain(&HeaderMap::new()).is_ok(),
            "an absent Content-Type declares nothing to refuse"
        );
        for accepted in ["text/plain", "text/plain; charset=utf-8", "Text/Plain"] {
            assert!(
                require_text_plain(&headers(&[("content-type", accepted)])).is_ok(),
                "{accepted} declares the operation's single body type"
            );
        }
        for refused in ["application/xml", "application/json", "text/html"] {
            let err =
                require_text_plain(&headers(&[("content-type", refused)])).expect_err("refused");
            assert!(
                matches!(err, ApiError::UnsupportedMediaType(_)),
                "a payload the service cannot process as text/plain MUST be \
                 415, got {err:?} for {refused}"
            );
        }
    }

    #[test]
    fn rm_value_rejects_simplified_content_type() {
        use openehr_rm::prelude::DvText;
        let h = headers(&[("content-type", "application/openehr.wt.flat+json")]);
        let err = rm_value::<DvText>(&h, &Bytes::from_static(b"{}")).expect_err("reject");
        assert!(
            matches!(err, ApiError::UnsupportedMediaType(_)),
            "a simplified Content-Type on a canonical RM op is 415: {err:?}"
        );
    }

    #[test]
    fn rm_body_decodes_from_both_json_and_xml() {
        use openehr_rm::prelude::DvText;

        let dv: DvText = openehr_its::json::from_canonical_value(
            &serde_json::json!({"_type": "DV_TEXT", "value": "hello"}),
        )
        .expect("dv_text");

        let xml = openehr_its::xml::runtime::to_xml(&dv, "value", Namespace::V2).expect("to xml");
        let mut xml_headers = HeaderMap::new();
        xml_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/xml"),
        );
        let from_xml = rm_value::<DvText>(&xml_headers, &Bytes::from(xml)).expect("xml decode");
        assert_eq!(ferroehr::versioning::audit::text_value(&from_xml), "hello");

        let json = openehr_its::json::to_canonical_json(&dv).into_bytes();
        let mut json_headers = HeaderMap::new();
        json_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let from_json = rm_value::<DvText>(&json_headers, &Bytes::from(json)).expect("json decode");
        assert_eq!(ferroehr::versioning::audit::text_value(&from_json), "hello");
    }

    /// The OPT 1.4 upload reads its XML body verbatim, so a JSON-declared
    /// payload is a `415`.
    #[test]
    fn text_body_reads_an_xml_payload_verbatim() {
        assert_eq!(
            text_body(&Bytes::from_static(b"<template/>")).unwrap(),
            "<template/>"
        );
    }

    /// A request payload declared in either lineage is read (the reader is
    /// namespace-agnostic); an unrecognized `version` is a payload the service
    /// cannot process as XML → `415` (`Resources.md` §XML Format).
    #[test]
    fn rm_value_accepts_both_lineages_and_refuses_an_unknown_one() {
        use openehr_rm::prelude::DvText;

        let dv: DvText = openehr_its::json::from_canonical_value(
            &serde_json::json!({"_type": "DV_TEXT", "value": "hello"}),
        )
        .expect("dv_text");

        for (declared, ns) in [
            ("application/xml", Namespace::V1),
            ("application/xml; version=1", Namespace::V1),
            ("application/xml; version=2", Namespace::V2),
        ] {
            let xml = openehr_its::xml::runtime::to_xml(&dv, "value", ns).expect("to xml");
            let decoded = rm_value::<DvText>(
                &headers(&[("content-type", declared)]),
                &Bytes::from(xml.clone()),
            )
            .unwrap_or_else(|e| panic!("{declared} must decode: {e:?} ({xml})"));
            assert_eq!(ferroehr::versioning::audit::text_value(&decoded), "hello");
        }

        let xml = openehr_its::xml::runtime::to_xml(&dv, "value", Namespace::V2).expect("to xml");
        let err = rm_value::<DvText>(
            &headers(&[("content-type", "application/xml; version=3")]),
            &Bytes::from(xml),
        )
        .expect_err("an unserved lineage is refused");
        assert!(
            matches!(err, ApiError::UnsupportedMediaType(_)),
            "an XML payload in a lineage the service cannot process is 415: {err:?}"
        );
    }
}
