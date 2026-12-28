// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `Prefer` request header (RFC 7240) and the `Preference-Applied`
//! answer of a write (ITS-REST overview `Requests_and_responses.md`
//! §Representation details negotiation).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 9): the wire boundary — one byte-to-JSON \
              step per route, consumed by the typed decode"
)]

use axum::response::Response;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use openehr_its::rest::runtime::ApiError;

use super::body::{body, empty, respond};
use crate::overview::error::RestError;

use super::{APPLICATION_JSON, APPLICATION_XML, CANONICAL, WireFormat, resolve_accept};

/// The `Prefer` request header (RFC 7240 §2).
const PREFER: HeaderName = HeaderName::from_static("prefer");
/// The `Preference-Applied` response header (RFC 7240 §3).
pub(crate) const PREFERENCE_APPLIED: HeaderName = HeaderName::from_static("preference-applied");

/// A preference a client may state on `Prefer` (ITS-REST overview
/// `Requests_and_responses.md` §Representation details negotiation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preference {
    /// `return=representation`: the full resource representation.
    Representation,
    /// `return=identifier`: only the affected resource's identifier.
    Identifier,
    /// `resolve_refs`: the `OBJECT_REF`s of a CONTRIBUTION resolved.
    ResolveRefs,
}

impl Preference {
    /// The preference token as RFC 7240 §2 writes it.
    fn token(self) -> &'static str {
        match self {
            Preference::Representation => "return=representation",
            Preference::Identifier => "return=identifier",
            Preference::ResolveRefs => "resolve_refs",
        }
    }
}

/// Whether `headers` state `preference` (RFC 7240 §2): one `Prefer` field or
/// several, each a comma-separated list whose items may carry parameters
/// after `;`, compared without case and without the optional whitespace
/// around `=`.
pub(crate) fn prefers(headers: &HeaderMap, preference: Preference) -> bool {
    headers
        .get_all(PREFER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|item| item.split(';').next())
        .any(|item| {
            let mut stated = item.split('=').map(str::trim);
            let mut token = preference.token().split('=');
            loop {
                match (stated.next(), token.next()) {
                    (None, None) => break true,
                    (Some(part), Some(expected)) if part.eq_ignore_ascii_case(expected) => {}
                    _ => break false,
                }
            }
        })
}

/// The return preference a write response applied, which the
/// `Preference-Applied` header declares (ITS-REST overview
/// `Requests_and_responses.md` §Representation details negotiation; RFC 7240
/// §3).
///
/// [`Identifier`](AppliedPreference::Identifier) carries the identifier it
/// renders, so an identifier response always has a body (§"Prefer only
/// identifier").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppliedPreference<'a> {
    /// `return=minimal` — the default when no `Prefer` is sent: no body, and
    /// "if no response body is returned, the service SHOULD use `204 No
    /// Content`" (§"Prefer minimal, identifier or full representation
    /// response").
    Minimal,
    /// `return=identifier` — a body carrying only the affected resource's
    /// identifier (the `&str` is that identifier).
    Identifier(&'a str),
    /// `return=representation` — the full resource representation.
    Representation,
}

impl AppliedPreference<'_> {
    /// The `Preference-Applied` field value this outcome declares.
    pub(crate) fn token(self) -> &'static str {
        match self {
            AppliedPreference::Minimal => "return=minimal",
            AppliedPreference::Identifier(_) => "return=identifier",
            AppliedPreference::Representation => "return=representation",
        }
    }
}

/// Declare the applied return preference on a write response — the ONE place
/// `Preference-Applied` is written, so every write path (canonical RM,
/// JSON-only, demographic, template upload, item-tag collection, and the
/// Simplified-Formats commit) states its outcome the same way.
///
/// NOTE: the header is emitted on every write, including requests that carry
/// no `Prefer` at all — the applied preference is then the spec default,
/// `return=minimal` ("If no `Prefer` header is provided, the default behavior
/// is assumed to be `return=minimal`", §Representation details negotiation).
/// RFC 7240 §3 permits an unsolicited `Preference-Applied`, and stating the
/// applied default is what makes the behaviour uniform across write paths.
fn set_preference_applied(resp: &mut Response, applied: AppliedPreference<'_>) {
    resp.headers_mut().insert(
        PREFERENCE_APPLIED,
        HeaderValue::from_static(applied.token()),
    );
}

/// The return preference a write can actually apply, given the identifier (if
/// any) the write produced.
///
/// `return=identifier` is honoured only when there IS an identifier to return:
/// its whole contract is a non-empty identifier body with a `201`/`200` status
/// (§"Prefer only identifier"), so a write that produced no resource metadata
/// cannot honour it. Rather than emit an empty (possibly `204`) body while
/// claiming `Preference-Applied: return=identifier`, the server applies — and
/// declares — the default `return=minimal`.
fn resolve_write_preference<'a>(
    headers: &HeaderMap,
    uid: Option<&'a str>,
) -> AppliedPreference<'a> {
    if prefers(headers, Preference::Representation) {
        return AppliedPreference::Representation;
    }
    match (prefers(headers, Preference::Identifier), uid) {
        (true, Some(uid)) => AppliedPreference::Identifier(uid),
        _ => AppliedPreference::Minimal,
    }
}

/// The status of an applied `return=identifier` write: the minimal status
/// unless that is `204 No Content`, which the identifier variant forbids —
/// "the status will be `201 Created` or `200 OK`, never `204 No Content`"
/// (§"Prefer only identifier") — in which case the representation status
/// (`200`/`201`) carries the identifier body.
fn identifier_status(minimal_status: StatusCode, repr_status: StatusCode) -> StatusCode {
    if minimal_status == StatusCode::NO_CONTENT {
        repr_status
    } else {
        minimal_status
    }
}

/// The identifier a stored write answers `return=identifier` with.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Named<'a> {
    /// The `{uid}` of a resource (`Identifier.yaml`).
    Uid(&'a str),
    /// The `{template_id}` of a template (`TemplateIdentifier.yaml`).
    TemplateId(&'a str),
}

/// The one answer of a write that is stored: `representation` when the caller
/// asked for it, the identifier `named`, or no body, with the preference it
/// applied declared.
///
/// The caller hands over what would read and render it, which runs only when
/// it is asked for, boxed, so an answer without a body pays nothing for it. The answer is no `Result`: a representation that
/// cannot be read or rendered is left out.
///
/// NOTE: ITS-REST overview, HTTP status codes, `201` is "The request has been fulfilled", and
/// RFC 7240 §2 lets a server leave a preference unapplied: what is stored is answered as stored.
pub(crate) async fn answer_stored<R>(
    headers: &HeaderMap,
    (minimal_status, repr_status): (StatusCode, StatusCode),
    named: Option<Named<'_>>,
    representation: impl FnOnce() -> R,
) -> Response
where
    R: Future<Output = Result<Response, RestError>>,
{
    let uid = named.map(|named| match named {
        Named::Uid(id) | Named::TemplateId(id) => id,
    });
    match (resolve_write_preference(headers, uid), named) {
        (AppliedPreference::Representation, _) => {
            shown(minimal_status, Box::pin(representation())).await
        }
        (applied @ AppliedPreference::Identifier(_), Some(named)) => {
            let status = identifier_status(minimal_status, repr_status);
            let out = match named {
                Named::Uid(uid) => identifier_response(headers, status, uid),
                Named::TemplateId(id) => body(
                    status,
                    APPLICATION_JSON,
                    openehr_its::json::to_canonical_json(&serde_json::json!({ "template_id": id })),
                ),
            };
            declaring(out, applied)
        }
        _ => declaring(empty(minimal_status), AppliedPreference::Minimal),
    }
}

/// The answer of a stored write that carries `representation` whatever `Prefer`
/// says, or no body with `minimal_status` when it cannot be read or rendered
/// ([`answer_stored`]).
pub(crate) async fn shown(
    minimal_status: StatusCode,
    representation: impl Future<Output = Result<Response, RestError>>,
) -> Response {
    let (status, cause) = match representation.await {
        Ok(rendered) if rendered.status().is_success() => {
            return declaring(rendered, AppliedPreference::Representation);
        }
        Ok(refused) => (refused.status(), None),
        Err(error) => (error.status(), error.fault()),
    };
    tracing::warn!(
        status = status.as_u16(),
        cause,
        "a stored write is answered without its representation, which could not be read or rendered"
    );
    declaring(empty(minimal_status), AppliedPreference::Minimal)
}

/// `out` declaring the preference it applied.
fn declaring(mut out: Response, applied: AppliedPreference<'_>) -> Response {
    set_preference_applied(&mut out, applied);
    out
}

/// The body a stored write is answered with, as the service handed it over.
///
/// # Errors
/// A `500` for the `null` of a stored write the service could not read back.
pub(crate) fn at_hand(body: &serde_json::Value) -> Result<&serde_json::Value, RestError> {
    if body.is_null() {
        return Err(RestError::from(ApiError::Internal(
            "the stored version could not be read back".to_owned(),
        )));
    }
    Ok(body)
}

/// Render a `return=identifier` response body: `{ "uid": "<uid>" }` in JSON, or
/// the `<uid>` element when XML is negotiated.
pub(crate) fn identifier_response(headers: &HeaderMap, status: StatusCode, uid: &str) -> Response {
    match resolve_accept(headers, CANONICAL, WireFormat::CanonicalJson) {
        Some(WireFormat::CanonicalXml) => {
            // The OAS defines the identifier body only for JSON; the spec is
            // silent on an XML shape, so we emit a minimal `<uid>` element as
            // the direct XML equivalent of the JSON `{uid}`.
            body(
                status,
                APPLICATION_XML,
                format!("<uid>{}</uid>", xml_escape(uid)),
            )
        }
        _ => body(
            status,
            APPLICATION_JSON,
            openehr_its::json::to_canonical_json(&serde_json::json!({ "uid": uid })),
        ),
    }
}

/// Escape the XML text-content special characters.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Render a sub-collection write (the `ITEM_TAG` list of a target): the stored
/// collection at `repr_status` on `Prefer: return=representation` or
/// `return=identifier`, otherwise the empty `minimal_status` body, and the
/// applied preference declared either way.
// NOTE: the release is silent on a tag write's `return=identifier` answer, and RFC 7240 §4.2
// lets the server pick it; by owner decision (#4475) it is the stored tag list.
pub(crate) async fn write_collection(
    headers: &HeaderMap,
    minimal_status: StatusCode,
    repr_status: StatusCode,
    body: &serde_json::Value,
) -> Response {
    let mut out = if prefers(headers, Preference::Identifier) {
        shown(minimal_status, async {
            Ok(respond(headers, repr_status, body))
        })
        .await
    } else {
        answer_stored(headers, (minimal_status, repr_status), None, || async {
            Ok(respond(headers, repr_status, body))
        })
        .await
    };
    if out.status() == repr_status && !prefers(headers, Preference::Representation) {
        set_preference_applied(&mut out, AppliedPreference::Identifier(""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    fn preference_applied(resp: &Response) -> Option<String> {
        resp.headers()
            .get("preference-applied")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    #[tokio::test]
    async fn a_stored_write_is_a_success_whatever_its_representation_does() {
        for (minimal, repr) in [
            (StatusCode::CREATED, StatusCode::CREATED),
            (StatusCode::NO_CONTENT, StatusCode::OK),
        ] {
            let asked = headers(&[("prefer", "return=representation")]);
            let named = Some(Named::Uid("uid"));
            let unread = || async { Err(at_hand(&serde_json::Value::Null).expect_err("nothing")) };
            let unrendered = || async { Ok(empty(StatusCode::NOT_ACCEPTABLE)) };
            for answer in [
                answer_stored(&asked, (minimal, repr), named, unread).await,
                answer_stored(&asked, (minimal, repr), named, unrendered).await,
            ] {
                assert_eq!(answer.status(), minimal);
                assert_eq!(
                    preference_applied(&answer).as_deref(),
                    Some("return=minimal")
                );
            }
            let read = || async { Ok(empty(repr)) };
            let answer = answer_stored(&asked, (minimal, repr), named, read).await;
            assert_eq!(answer.status(), repr);
            assert_eq!(
                preference_applied(&answer).as_deref(),
                Some("return=representation")
            );
        }
    }

    #[tokio::test]
    async fn a_representation_nobody_asked_for_is_never_read() {
        for (prefer, status, applied) in [
            ("return=minimal", StatusCode::NO_CONTENT, "return=minimal"),
            ("return=identifier", StatusCode::OK, "return=identifier"),
        ] {
            let answer = answer_stored(
                &headers(&[("prefer", prefer)]),
                (StatusCode::NO_CONTENT, StatusCode::OK),
                Some(Named::Uid("uid")),
                || async { panic!("nothing asked for a representation") },
            )
            .await;
            assert_eq!(answer.status(), status);
            assert_eq!(preference_applied(&answer).as_deref(), Some(applied));
        }
    }

    #[test]
    fn prefer_default_is_minimal() {
        let representation = Preference::Representation;
        assert!(!prefers(&HeaderMap::new(), representation));
        assert!(!prefers(
            &headers(&[("prefer", "return=minimal")]),
            representation
        ));
        assert!(prefers(
            &headers(&[("prefer", "return=representation")]),
            representation
        ));
        assert!(prefers(
            &headers(&[("prefer", "RETURN=REPRESENTATION")]),
            representation
        ));
    }

    #[test]
    fn prefers_identifier_detects_return_identifier() {
        let identifier = Preference::Identifier;
        assert!(prefers(
            &headers(&[("prefer", "return=identifier")]),
            identifier
        ));
        assert!(prefers(
            &headers(&[("prefer", "RETURN=IDENTIFIER")]),
            identifier
        ));
        assert!(!prefers(
            &headers(&[("prefer", "return=minimal")]),
            identifier
        ));
        assert!(!prefers(&HeaderMap::new(), identifier));
    }

    #[test]
    fn the_preference_is_read_from_every_prefer_field() {
        let mut headers = HeaderMap::new();
        assert!(!prefers(&headers, Preference::Representation));
        headers.append("prefer", HeaderValue::from_static("respond-async, wait=10"));
        assert!(!prefers(&headers, Preference::Representation));
        headers.append(
            "prefer",
            HeaderValue::from_static("return = representation; x=1"),
        );
        assert!(prefers(&headers, Preference::Representation));
        let mut minimal = HeaderMap::new();
        minimal.insert("prefer", HeaderValue::from_static("return=minimal"));
        assert!(!prefers(&minimal, Preference::Representation));
    }

    #[test]
    fn resolve_refs_is_read_among_other_preferences() {
        let h = headers(&[("prefer", "return=representation, resolve_refs")]);
        assert!(prefers(&h, Preference::ResolveRefs));
        assert!(!prefers(&HeaderMap::new(), Preference::ResolveRefs));
    }

    /// `Requests_and_responses.md` §"Prefer only identifier": the identifier
    /// variant "implies minimal response semantics, but with a non-empty
    /// response body (i.e. the status will be `201 Created` or `200 OK`, never
    /// `204 No Content`)" — across every (minimal, representation) status pair
    /// a write route uses.
    #[test]
    fn identifier_status_is_never_204() {
        let pairs = [
            (StatusCode::NO_CONTENT, StatusCode::OK),
            (StatusCode::CREATED, StatusCode::CREATED),
            (StatusCode::OK, StatusCode::OK),
            (StatusCode::NO_CONTENT, StatusCode::CREATED),
        ];
        for (minimal, repr) in pairs {
            let got = identifier_status(minimal, repr);
            assert_ne!(
                got,
                StatusCode::NO_CONTENT,
                "return=identifier is `201 Created` or `200 OK`, never `204 No Content` \
                 (overview §Prefer only identifier); minimal={minimal}, repr={repr}"
            );
            assert!(
                got == StatusCode::OK || got == StatusCode::CREATED,
                "return=identifier status must be 200 or 201, got {got}"
            );
        }
    }

    /// The identifier branch is unreachable without an identifier to render,
    /// so an applied `return=identifier` can never degrade into the empty
    /// (possibly `204`) minimal body.
    #[test]
    fn resolve_write_preference_needs_a_uid_for_identifier() {
        let h = headers(&[("prefer", "return=identifier")]);
        assert_eq!(
            resolve_write_preference(&h, Some("v::s::1")),
            AppliedPreference::Identifier("v::s::1")
        );
        assert_eq!(
            resolve_write_preference(&h, None),
            AppliedPreference::Minimal,
            "an unhonourable return=identifier applies the default return=minimal \
             (overview §Representation details negotiation)"
        );
        assert_eq!(
            resolve_write_preference(&HeaderMap::new(), Some("v::s::1")),
            AppliedPreference::Minimal
        );
        assert_eq!(
            resolve_write_preference(
                &headers(&[("prefer", "return=representation")]),
                Some("v::s::1")
            ),
            AppliedPreference::Representation
        );
    }

    /// `Preference-Applied` on the identifier path is the same header the
    /// shared setter writes for every other write route.
    #[test]
    fn set_preference_applied_renders_each_token() {
        let mut out = empty(StatusCode::OK);
        set_preference_applied(&mut out, AppliedPreference::Minimal);
        assert_eq!(preference_applied(&out).as_deref(), Some("return=minimal"));
        set_preference_applied(&mut out, AppliedPreference::Identifier("v::s::1"));
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=identifier")
        );
        set_preference_applied(&mut out, AppliedPreference::Representation);
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=representation")
        );
    }
}
