// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versioned-resource responses: the weak `ETag`, `Last-Modified` and
//! `Location` headers (ITS-REST overview `Requests_and_responses.md`
//! §"`ETag` and Last-Modified", §Location) and the read, write and delete
//! renderers that carry them.

use axum::response::{IntoResponse, Response};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use openehr_its::rest::runtime::ApiError;
use openehr_its::xml::runtime::ToXml;
use serde::de::DeserializeOwned;

use ferroehr::service::definition::types::UnverifiedBinding;
use ferroehr::service::response::{RawServiceResponse, ResourceMeta, ServiceResponse};
use ferroehr::versioning::notice::ImportNotices;

use super::body::{empty, respond_read, respond_rm, respond_typed};
use super::coding::Precompressed;
use super::prefer::{Named, answer_stored, at_hand, shown};
use crate::overview::error::RestError;

/// Format an HTTP-date (RFC 7231 IMF-fixdate, always GMT) for `Last-Modified`.
pub(crate) fn http_date(at: jiff::Timestamp) -> String {
    at.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// The tree of the REST surface a versioned resource lives under, which
/// decides its `Location` and the domain of its access record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tree {
    /// An EHR or a resource under `/ehr/{ehr_id}`.
    Ehr,
    /// A party, a party relationship or a demographic contribution under
    /// `/demographic`, which no EHR scopes.
    Demographic,
}

/// Build the (path-absolute) `Location` URL for a resource of `tree`.
pub(crate) fn location(
    base_path: &str,
    tree: Tree,
    ehr_id: &str,
    segment: Option<&str>,
    uid: &str,
) -> String {
    match (tree, segment) {
        (Tree::Ehr, Some(seg)) => format!("{base_path}/ehr/{ehr_id}/{seg}/{uid}"),
        (Tree::Ehr, None) => format!("{base_path}/ehr/{ehr_id}"),
        (Tree::Demographic, Some(seg)) => format!("{base_path}/demographic/{seg}/{uid}"),
        (Tree::Demographic, None) => format!("{base_path}/demographic/{uid}"),
    }
}

/// The `ETag` header value for a resource identifier: the weak form `W/"{uid}"`
/// (overview §"`ETag` and Last-Modified" — the `W/` weakness indicator is a MUST).
pub(crate) fn resource_etag(uid: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(&format!("W/\"{uid}\"")).ok()
}

/// Set the weak `ETag` of a resource identifier on a response (overview
/// §"`ETag` and Last-Modified" — the value "is usually taken from e.g.
/// `VERSIONED_OBJECT.uid.value`, `VERSION.uid.value`, `EHR.ehr_id.value`").
/// The single place the `W/"…"` header is written.
pub(crate) fn set_etag(resp: &mut Response, uid: &str) {
    if let Some(etag) = resource_etag(uid) {
        resp.headers_mut().insert(header::ETAG, etag);
    }
}

/// The response header that says the body leaves out what the caller may
/// not read: an `EHR_ACCESS` without its marking, and with no signature on a
/// version. No openEHR spec governs it: our own design (#6165).
pub(crate) const H_REDACTED: &str = "redacted";

/// What a redacted body leaves out, the value of [`H_REDACTED`].
const REDACTED: &str = "marking";

/// Set the [`H_REDACTED`] header on a response.
pub(crate) fn set_redacted(resp: &mut Response) {
    resp.headers_mut()
        .insert(H_REDACTED, HeaderValue::from_static(REDACTED));
}

/// The response header that counts what a commit accepted without anyone
/// checking it: `not-checked=2`. It names no path, code or value, since a
/// header ends up in proxy logs. No openEHR spec governs it: our own design
/// (#8189).
pub(crate) const H_NOTICES: &str = "ferroehr-notices";

/// The relation type of the link to a version's notices (RFC 8288 §2.1.2).
const NOTICES_RELATION: &str = "https://ferroehr.eu/rel/notices";

/// Set the [`H_NOTICES`] header of the commit `meta` describes, and a `Link`
/// to the notices of each version that has any. A commit with none sets
/// neither.
pub(crate) fn set_notices(resp: &mut Response, extensions_path: &str, meta: &ResourceMeta) {
    let count: usize = meta.not_checked.iter().map(|(_, count)| count).sum();
    if count == 0 {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&format!("not-checked={count}")) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
    for (uid, _) in &meta.not_checked {
        let link = format!(
            "<{extensions_path}/ehr/{}/composition/{uid}/notices>; rel=\"{NOTICES_RELATION}\"",
            meta.ehr_id
        );
        if let Ok(link) = HeaderValue::from_str(&link) {
            resp.headers_mut().append(header::LINK, link);
        }
    }
}

/// The response header that lists the term bindings of an uploaded ADL 2
/// artefact nobody could verify, the warning VETDF asks for (AM AOM2
/// `master03-archetype_package.adoc` §Validity Rules). A definition holds no
/// patient's data. No openEHR spec governs the header: our own design (#8189).
pub(crate) const H_UNVERIFIED: &str = "ferroehr-unverified-bindings";

/// The longest [`H_UNVERIFIED`] value, half of the 8 KiB a common proxy takes
/// for all headers. [`H_NOTICES`] counts the bindings that do not fit too.
const UNVERIFIED_BYTES: usize = 4096;

/// Set the [`H_NOTICES`] and [`H_UNVERIFIED`] headers of an ADL 2 upload; without
/// an unverified binding neither.
pub(crate) fn set_unverified(resp: &mut Response, unverified: &[UnverifiedBinding]) {
    if unverified.is_empty() {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&format!("not-checked={}", unverified.len())) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
    let mut list = String::new();
    for binding in unverified {
        let item = format!(
            "{};key={};terminology={};system={};reason={}",
            sf_string(&binding.target),
            sf_string(&binding.key),
            sf_string(&binding.terminology),
            sf_string(&binding.system),
            binding.reason.as_str()
        );
        if list.len() + item.len() + 2 > UNVERIFIED_BYTES {
            break;
        }
        if !list.is_empty() {
            list.push_str(", ");
        }
        list.push_str(&item);
    }
    if let Ok(value) = HeaderValue::from_str(&list) {
        resp.headers_mut().insert(H_UNVERIFIED, value);
    }
}

/// `text` as a structured field string (RFC 9651 §4.1.6), which holds printable
/// ASCII: any other character is written percent-encoded.
fn sf_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            _ => out.push_str(&urlencoding::encode(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out.push('"');
    out
}

/// Set the [`H_NOTICES`] header of an import to what no template checked, each
/// kind with something to count; none sets no header. The versions list their
/// own notices. Our own design (#8335).
pub(crate) fn set_import_notices(resp: &mut Response, notices: ImportNotices) {
    let counted: Vec<String> = [
        ("template-missing", notices.template_missing),
        ("template-refused", notices.template_refused),
        ("not-checked", notices.not_checked),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(kind, count)| format!("{kind}={count}"))
    .collect();
    if counted.is_empty() {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&counted.join(", ")) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
}

/// Set the `Last-Modified` header to `at`, an HTTP-date (RFC 9110 §8.8.2).
pub(crate) fn set_last_modified(resp: &mut Response, at: jiff::Timestamp) {
    if let Ok(lm) = HeaderValue::from_str(&http_date(at)) {
        resp.headers_mut().insert(header::LAST_MODIFIED, lm);
    }
}

/// Set the versioning headers on a response: the weak `ETag` and — when the
/// metadata carries a commit time — `Last-Modified` (overview §"`ETag` and
/// Last-Modified": both SHOULD accompany `VERSION`/`VERSIONED_OBJECT`
/// responses). No `Location`: overview §Location scopes it to creation and
/// redirect responses, and §"Deprecated headers" deprecates it on `GET` and
/// `DELETE`. Also stamps the access record's object, in the domain of `tree`.
pub(crate) fn set_versioning_headers(resp: &mut Response, meta: &ResourceMeta, tree: Tree) {
    set_etag(resp, &meta.uid);
    if let Some(at) = meta.last_modified {
        set_last_modified(resp, at);
    }
    if meta.redacted {
        set_redacted(resp);
    }
    let (ehr_id, domain) = match tree {
        Tree::Ehr => (Some(meta.ehr_id.clone()), None),
        Tree::Demographic => (
            None,
            Some(ferroehr::system_log::event::AccessDomain::Demographic),
        ),
    };
    resp.extensions_mut()
        .insert(crate::system_log::middleware::AuditObject {
            ehr_id,
            uid: Some(meta.uid.clone()),
            result_count: None,
            domain,
            origins: meta.origins.clone(),
            origin_count: (!meta.origins.is_empty())
                .then(|| u64::try_from(meta.origins.len()).unwrap_or(u64::MAX)),
            content: (!meta.content.is_empty()).then(|| {
                ferroehr::system_log::categories::AccessedContent::Objects(meta.content.clone())
            }),
            ..crate::system_log::middleware::AuditObject::default()
        });
}

/// A `304 Not Modified` for a read of the version `meta` names, with its
/// versioning headers and access record object, when `If-None-Match` lists
/// its entity tag or `*` (RFC 9110 §13.1.2, weak comparison: the server's
/// tags are weak, overview §"`ETag` and Last-Modified"); `None` otherwise.
/// The read was judged and is recorded as the access it is; whether a `304`
/// records the same action as a `200` is our own design (#5778).
pub(crate) fn not_modified(
    headers: &HeaderMap,
    meta: &ResourceMeta,
    tree: Tree,
) -> Option<Response> {
    let opaque = format!("\"{}\"", meta.uid);
    let listed = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == opaque);
    listed.then(|| {
        let mut resp = empty(StatusCode::NOT_MODIFIED);
        set_versioning_headers(&mut resp, meta, tree);
        resp
    })
}

/// Set the full create/update response headers: the versioning headers plus
/// the `Location` of the version this request created (overview §Location:
/// "resource creation … or redirect responses"; an openEHR update commits a
/// new VERSION, which is a newly created resource at that URL).
fn set_resource_headers(
    resp: &mut Response,
    base_path: &str,
    tree: Tree,
    segment: Option<&str>,
    meta: &ResourceMeta,
) {
    set_versioning_headers(resp, meta, tree);
    let url = location(base_path, tree, &meta.ehr_id, segment, &meta.uid);
    if let Ok(loc) = HeaderValue::from_str(&url) {
        resp.headers_mut().insert(header::LOCATION, loc);
    }
}

/// A write that is stored, and what its answer names: the one door through
/// which a versioned write of any route is answered.
///
/// Both answers are a [`Response`] and no `Result`, and run what the route
/// reads and renders on their own, so nothing that fails after the
/// commit turns a stored write into an error ([`answer_stored`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored<'a> {
    /// The headers of the request.
    pub(crate) headers: &'a HeaderMap,
    /// The path the `Location` starts with.
    pub(crate) base_path: &'a str,
    /// The tree the resource lives under.
    pub(crate) tree: Tree,
    /// The path segment of the resource's kind.
    pub(crate) segment: Option<&'a str>,
    /// The status without a body and with a representation.
    pub(crate) statuses: (StatusCode, StatusCode),
    /// The identity of the stored version.
    pub(crate) meta: Option<&'a ResourceMeta>,
}

impl Stored<'_> {
    /// The answer the request's `Prefer` asks for, whose `representation` is
    /// read and rendered only when it is asked for.
    ///
    /// The representation is boxed when it runs, so no route carries it on its stack.
    pub(crate) async fn answer<R>(self, representation: impl FnOnce() -> R) -> Response
    where
        R: Future<Output = Result<Response, RestError>>,
    {
        let named = self.meta.map(|meta| Named::Uid(&meta.uid));
        self.identified(answer_stored(self.headers, self.statuses, named, representation).await)
    }

    /// The answer that carries `representation` whatever `Prefer` says, for a
    /// form the `Accept` chose.
    pub(crate) async fn shown<R>(self, representation: impl FnOnce() -> R) -> Response
    where
        R: Future<Output = Result<Response, RestError>>,
    {
        self.identified(shown(self.statuses.0, Box::pin(representation())).await)
    }

    /// [`Self::answer`] over the canonical `body` of the RM type `T` the
    /// service answered the write with, `null` when it could not read it back.
    #[expect(
        clippy::disallowed_types,
        reason = "owner-approved 2026-08-03 (#1694): ServiceResponse::body, the canonical fragment \
                  the service answered the write with"
    )]
    pub(crate) async fn answer_rm<T>(self, body: &serde_json::Value, root_tag: &str) -> Response
    where
        T: DeserializeOwned + ToXml,
    {
        self.answer(|| async {
            let body = at_hand(body)?;
            Ok(respond_rm::<T>(
                self.headers,
                self.statuses.1,
                body,
                root_tag,
            ))
        })
        .await
    }

    /// `out` with the versioning headers and the `Location` of the version.
    fn identified(self, mut out: Response) -> Response {
        if let Some(meta) = self.meta {
            set_resource_headers(&mut out, self.base_path, self.tree, self.segment, meta);
        }
        out
    }
}

/// Render a `200 OK` read of a single spec-typed RM object, additionally
/// setting the weak `ETag`/`Last-Modified`. No `Location` (overview §Location).
pub(crate) fn read_rm<T>(headers: &HeaderMap, resp: &ServiceResponse, root_tag: &str) -> Response
where
    T: DeserializeOwned + ToXml,
{
    let mut out = respond_rm::<T>(headers, StatusCode::OK, &resp.body, root_tag);
    if let Some(meta) = &resp.meta {
        set_versioning_headers(&mut out, meta, Tree::Ehr);
    }
    out
}

/// [`read_rm`] over the typed RM value `resp` carries, written straight to
/// canonical JSON or XML ([`respond_typed`]).
pub(crate) fn read_typed<T>(
    headers: &HeaderMap,
    resp: &ServiceResponse<T>,
    root_tag: &str,
) -> Response
where
    T: serde::Serialize + ToXml,
{
    let mut out = respond_typed(headers, StatusCode::OK, &resp.body, root_tag);
    if let Some(meta) = &resp.meta {
        set_versioning_headers(&mut out, meta, Tree::Ehr);
    }
    out
}

/// [`read_rm`] over a read body that may still be the stored canonical text
/// ([`respond_read`]).
pub(crate) fn read_raw_rm<T>(
    headers: &HeaderMap,
    resp: RawServiceResponse,
    root_tag: &str,
    tree: Tree,
    served: Precompressed,
) -> Response
where
    T: DeserializeOwned + ToXml,
{
    let RawServiceResponse { body, meta, .. } = resp;
    let mut out = respond_read::<T>(headers, StatusCode::OK, (body, served), root_tag);
    if let Some(meta) = &meta {
        set_versioning_headers(&mut out, meta, tree);
    }
    out
}

/// A `204 No Content` delete outcome carrying the deleted version's weak
/// `ETag`/`Last-Modified`. No `Location` (overview §Location).
pub(crate) fn deleted_with_headers(resp: &ServiceResponse) -> Response {
    let mut out = empty(StatusCode::NO_CONTENT);
    if let Some(meta) = &resp.meta {
        set_versioning_headers(&mut out, meta, Tree::Ehr);
    }
    out
}

/// Render an error response, additionally setting the latest-version `ETag` the
/// spec requires on a `409`/`412` (overview §"If-Match and accidental
/// overwrites": the service "SHOULD return also latest `version_uid` in the
/// `ETag` response headers"). No `Location` on the error path.
pub(crate) fn error_with_meta(
    error: ApiError,
    meta: Option<&ResourceMeta>,
    tree: Tree,
) -> Response {
    let mut out = RestError::from(error).into_response();
    if let Some(meta) = meta {
        set_versioning_headers(&mut out, meta, tree);
    }
    out
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "wire assertions are raw JSON by the testing rule (.claude/rules/testing.md \
              §Test-fixture construction)"
)]
mod tests {
    use super::*;
    use crate::overview::negotiate::APPLICATION_JSON;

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

    fn content_type(resp: &Response) -> Option<String> {
        resp.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    /// The bindings an upload could not verify are listed as RFC 9651 strings with
    /// their parameters, and the count holds the ones that do not fit.
    #[test]
    fn unverified_bindings_are_listed_and_all_counted() {
        let binding = |target: &str| UnverifiedBinding {
            key: "id1".to_owned(),
            terminology: "SNOMED-CT".to_owned(),
            target: target.to_owned(),
            system: "http://snomed.info/sct".to_owned(),
            reason: ferroehr::versioning::notice::Unchecked::Unreachable,
        };
        let answer = |unverified: &[UnverifiedBinding]| {
            let mut resp = StatusCode::CREATED.into_response();
            set_unverified(&mut resp, unverified);
            [H_NOTICES, H_UNVERIFIED].map(|name| {
                let value = resp.headers().get(name)?;
                Some(value.to_str().expect("printable ASCII").to_owned())
            })
        };
        assert_eq!(answer(&[]), [None, None]);
        assert_eq!(
            answer(&[binding("a \"b\" é")]),
            [
                Some("not-checked=1".to_owned()),
                Some(
                    r#""a \"b\" %C3%A9";key="id1";terminology="SNOMED-CT";system="http://snomed.info/sct";reason=unreachable"#
                        .to_owned()
                )
            ]
        );
        let many = vec![binding("http://snomed.info/id/50121007"); 100];
        let [count, list] = answer(&many);
        assert_eq!(count.as_deref(), Some("not-checked=100"));
        let list = list.expect("a list");
        assert!(list.len() <= UNVERIFIED_BYTES && list.ends_with("reason=unreachable"));
    }

    const BASE: &str = "/ferroehr/rest/openehr/v1";

    async fn write_rm<T: DeserializeOwned + ToXml>(
        headers: &HeaderMap,
        base_path: &str,
        minimal: StatusCode,
        representation: StatusCode,
        segment: Option<&str>,
        resp: &ServiceResponse,
        root_tag: &str,
    ) -> Response {
        let stored = Stored {
            headers,
            base_path,
            tree: Tree::Ehr,
            segment,
            statuses: (minimal, representation),
            meta: resp.meta.as_ref(),
        };
        stored.answer_rm::<T>(&resp.body, root_tag).await
    }

    fn etag(resp: &Response) -> Option<String> {
        resp.headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    fn loc(resp: &Response) -> Option<String> {
        resp.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    fn preference_applied(resp: &Response) -> Option<String> {
        resp.headers()
            .get("preference-applied")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }

    #[test]
    fn location_builds_per_segment() {
        assert_eq!(
            location(BASE, Tree::Ehr, "e1", None, "e1"),
            format!("{BASE}/ehr/e1")
        );
        assert_eq!(
            location(BASE, Tree::Ehr, "e1", Some("composition"), "v::s::1"),
            format!("{BASE}/ehr/e1/composition/v::s::1")
        );
    }

    fn meta(ehr: &str, uid: &str) -> ResourceMeta {
        ResourceMeta::new(ehr.to_owned(), uid.to_owned())
    }

    #[tokio::test]
    async fn write_rm_minimal_is_headers_only() {
        use openehr_rm::prelude::Composition;
        let value = serde_json::json!({"_type": "COMPOSITION"});
        let resp = ServiceResponse::new(value, meta("e1", "v::s::1"));
        let out = write_rm::<Composition>(
            &HeaderMap::new(),
            BASE,
            StatusCode::CREATED,
            StatusCode::CREATED,
            Some("composition"),
            &resp,
            "composition",
        )
        .await;
        assert_eq!(out.status(), StatusCode::CREATED);
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::1\""));
        assert_eq!(
            loc(&out).as_deref(),
            Some(&*format!("{BASE}/ehr/e1/composition/v::s::1"))
        );
        assert_eq!(content_type(&out), None);
        assert_eq!(preference_applied(&out).as_deref(), Some("return=minimal"));
    }

    #[tokio::test]
    async fn write_rm_representation_returns_body() {
        use openehr_rm::prelude::Composition;
        let value = serde_json::json!({"_type": "COMPOSITION"});
        let resp = ServiceResponse::new(value, meta("e1", "v::s::2"));
        let h = headers(&[("prefer", "return=representation")]);
        let out = write_rm::<Composition>(
            &h,
            BASE,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
            Some("composition"),
            &resp,
            "composition",
        )
        .await;
        assert_eq!(out.status(), StatusCode::OK);
        assert_eq!(content_type(&out).as_deref(), Some(APPLICATION_JSON));
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::2\""));
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=representation")
        );
    }

    #[test]
    fn deleted_with_headers_is_204_with_weak_etag_no_location() {
        let resp = ServiceResponse::deleted(meta("e1", "v::s::3"));
        let out = deleted_with_headers(&resp);
        assert_eq!(out.status(), StatusCode::NO_CONTENT);
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::3\""));
        assert!(loc(&out).is_none());
    }

    #[test]
    fn error_with_meta_sets_latest_version_etag_only() {
        let out = error_with_meta(
            ApiError::PreconditionFailed("stale".to_owned()),
            Some(&meta("e1", "v::s::5")),
            Tree::Ehr,
        );
        assert_eq!(out.status(), StatusCode::PRECONDITION_FAILED);
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::5\""));
        assert!(loc(&out).is_none());
    }

    #[test]
    fn read_rm_emits_weak_etag_and_no_location() {
        use openehr_rm::prelude::Composition;
        let value = serde_json::json!({"_type": "COMPOSITION"});
        let resp = ServiceResponse::new(value, meta("e1", "v::s::7"));
        let out = read_rm::<Composition>(&HeaderMap::new(), &resp, "composition");
        assert_eq!(out.status(), StatusCode::OK);
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::7\""));
        assert!(loc(&out).is_none());
    }

    #[test]
    fn resource_etag_is_weak() {
        let v = resource_etag("8849182c::openEHRSys::2").expect("etag");
        assert_eq!(v.to_str().unwrap(), "W/\"8849182c::openEHRSys::2\"");
    }

    #[tokio::test]
    async fn write_rm_identifier_returns_uid_body() {
        use http_body_util::BodyExt;
        use openehr_rm::prelude::Composition;
        let value = serde_json::json!({"_type": "COMPOSITION"});
        let resp = ServiceResponse::new(value, meta("e1", "v::s::9"));
        let h = headers(&[("prefer", "return=identifier")]);
        let out = write_rm::<Composition>(
            &h,
            BASE,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
            Some("composition"),
            &resp,
            "composition",
        )
        .await;
        assert_eq!(out.status(), StatusCode::OK);
        assert_eq!(content_type(&out).as_deref(), Some(APPLICATION_JSON));
        assert_eq!(etag(&out).as_deref(), Some("W/\"v::s::9\""));
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=identifier")
        );
        let bytes = out.into_body().collect().await.expect("body").to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(body, serde_json::json!({ "uid": "v::s::9" }));
    }

    #[tokio::test]
    async fn write_rm_identifier_on_create_is_201_with_uid_body() {
        use http_body_util::BodyExt;
        use openehr_rm::prelude::Composition;
        let value = serde_json::json!({"_type": "COMPOSITION"});
        let resp = ServiceResponse::new(value, meta("e1", "v::s::1"));
        let h = headers(&[("prefer", "return=identifier")]);
        let out = write_rm::<Composition>(
            &h,
            BASE,
            StatusCode::CREATED,
            StatusCode::CREATED,
            Some("composition"),
            &resp,
            "composition",
        )
        .await;
        assert_eq!(out.status(), StatusCode::CREATED);
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=identifier")
        );
        let bytes = out.into_body().collect().await.expect("body").to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(body, serde_json::json!({ "uid": "v::s::1" }));
    }

    /// A write that yields no resource metadata cannot produce the identifier
    /// body the preference is defined by, so the server applies AND declares
    /// the default `return=minimal` — never `Preference-Applied:
    /// return=identifier` over an empty body (overview §Representation details
    /// negotiation: the header indicates the preference that "has been
    /// honored").
    #[tokio::test]
    async fn write_rm_identifier_without_meta_declares_minimal() {
        use openehr_rm::prelude::Composition;
        let resp = ServiceResponse::plain(serde_json::Value::Null);
        let h = headers(&[("prefer", "return=identifier")]);
        let out = write_rm::<Composition>(
            &h,
            BASE,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
            Some("composition"),
            &resp,
            "composition",
        )
        .await;
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=minimal"),
            "an unapplied preference is never claimed"
        );
        assert_eq!(out.status(), StatusCode::NO_CONTENT);
        assert!(etag(&out).is_none());
    }

    #[tokio::test]
    async fn write_rm_contribution_identifier_is_never_204() {
        use http_body_util::BodyExt;
        let value = serde_json::json!({"_type": "CONTRIBUTION"});
        let resp = ServiceResponse::new(value, meta("e1", "c::s::1"));
        let h = headers(&[("prefer", "return=identifier")]);
        let out = write_rm::<openehr_rm::prelude::Contribution>(
            &h,
            BASE,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
            Some("contribution"),
            &resp,
            "contribution",
        )
        .await;
        assert_eq!(
            out.status(),
            StatusCode::OK,
            "the identifier variant is 200/201, never 204 \
             (overview §Prefer only identifier)"
        );
        assert_eq!(
            preference_applied(&out).as_deref(),
            Some("return=identifier")
        );
        let bytes = out.into_body().collect().await.expect("body").to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(body, serde_json::json!({ "uid": "c::s::1" }));
    }

    #[tokio::test]
    async fn write_rm_contribution_identifier_without_meta_declares_minimal() {
        let resp = ServiceResponse::plain(serde_json::Value::Null);
        let h = headers(&[("prefer", "return=identifier")]);
        let out = write_rm::<openehr_rm::prelude::Contribution>(
            &h,
            BASE,
            StatusCode::NO_CONTENT,
            StatusCode::OK,
            Some("contribution"),
            &resp,
            "contribution",
        )
        .await;
        assert_eq!(preference_applied(&out).as_deref(), Some("return=minimal"));
        assert_eq!(out.status(), StatusCode::NO_CONTENT);
    }

    #[test]
    fn http_date_is_imf_fixdate() {
        let ts: jiff::Timestamp = "2009-07-22T19:15:56Z".parse().unwrap();
        assert_eq!(http_date(ts), "Wed, 22 Jul 2009 19:15:56 GMT");
    }

    #[test]
    fn set_resource_headers_emits_last_modified() {
        let ts: jiff::Timestamp = "2024-03-04T05:06:07Z".parse().unwrap();
        let m = ResourceMeta::new("e1".to_owned(), "v::s::1".to_owned()).with_last_modified(ts);
        let mut resp = empty(StatusCode::OK);
        set_resource_headers(&mut resp, BASE, Tree::Ehr, Some("composition"), &m);
        let lm = resp
            .headers()
            .get(header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok());
        assert_eq!(lm, Some("Mon, 04 Mar 2024 05:06:07 GMT"));
    }

    #[test]
    fn set_resource_headers_omits_last_modified_when_absent() {
        let m = ResourceMeta::new("e1".to_owned(), "v::s::1".to_owned());
        let mut resp = empty(StatusCode::OK);
        set_resource_headers(&mut resp, BASE, Tree::Ehr, Some("composition"), &m);
        assert!(resp.headers().get(header::LAST_MODIFIED).is_none());
    }
}
