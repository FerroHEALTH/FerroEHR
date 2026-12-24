// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! FerroEHR's problem types and the RFC 9457 problem details every error on
//! the openEHR and extension routes answers with.
//!
//! ITS-REST makes the status codes normative and the error body a MAY with an
//! example shape (`Requests_and_responses.md` §HTTP status codes), so the body
//! is RFC 9457 problem details (<https://www.rfc-editor.org/rfc/rfc9457>),
//! written through `ferrohealth_server::problem`. Each [`Kind`] is defined
//! once, under the book page that documents it ([`BASE`], RFC 9457 §4); a
//! refusal with no kind is `about:blank` (§4.2.1).
//!
//! The extension members are the additional error details ITS-REST lets a
//! service return when the request carries `Prefer: return=representation`
//! (`Requests_and_responses.md` §HTTP status codes); without it the problem
//! carries the five members of RFC 9457 §3.1 alone. [`finish`] chooses; the
//! stack sets the request id as the `instance`. A route under the FHIR base
//! answers an `OperationOutcome` instead, as FHIR R4 `http.html` prescribes.

use std::sync::LazyLock;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use ferroehr::versioning::object_version_id::entity_tag_value;
use ferrohealth_server::problem::{Problem, ProblemError, ProblemType, ProblemTypes};
use http::{HeaderValue, StatusCode, header};
use openehr_rm::draft::access_control::terminology::{Refusal, Term as _};
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;

use crate::overview::negotiate::prefer::{
    AppliedPreference, PREFERENCE_APPLIED, Preference, prefers,
};

/// The base URI every FerroEHR problem type is under: the book page that
/// documents each type at the anchor of its slug.
pub const BASE: &str = "https://ferroehr.eu/docs/latest/using-the-api/problems.html#";

/// FerroEHR's problem types, one per refusal a client can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An AQL text that does not parse, or that the query engine refuses.
    AqlInvalid,
    /// A query that ran past the server's execution budget.
    QueryTimeout,
    /// A payload that fails template, RM or terminology validation.
    ValidationFailed,
    /// A payload that is well-formed but cannot be processed.
    ContentInvalid,
    /// A request that conflicts with the resource's current state.
    Conflict,
    /// An `If-Match` that names a version other than the latest.
    VersionConflict,
    /// A request without usable credentials.
    Unauthenticated,
    /// An authenticated caller the access policy refuses.
    Forbidden,
    /// A record whose processing is restricted (GDPR Art. 18).
    ProcessingRestricted,
    /// A server that is temporarily unable to answer.
    Unavailable,
    /// A query judged on access state the replica is still refreshing.
    AccessRefreshing,
    /// A caller past its request rate.
    RateLimited,
    /// A dump/load archive the server cannot read as an export archive.
    ArchiveInvalid,
    /// A search by a value the deployment's mapping has no path for.
    SearchUnmapped,
    /// A MyHealth@EU contact point's request outside the patient of its
    /// treatment relationship confirmation.
    TrcPatientMismatch,
}

impl Kind {
    /// Every kind, in the order the book lists them.
    pub const ALL: [Self; 15] = [
        Self::AqlInvalid,
        Self::QueryTimeout,
        Self::ValidationFailed,
        Self::ContentInvalid,
        Self::Conflict,
        Self::VersionConflict,
        Self::Unauthenticated,
        Self::Forbidden,
        Self::ProcessingRestricted,
        Self::Unavailable,
        Self::AccessRefreshing,
        Self::RateLimited,
        Self::ArchiveInvalid,
        Self::SearchUnmapped,
        Self::TrcPatientMismatch,
    ];

    /// The slug the type URI ends in, the anchor on the book page.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::AqlInvalid => "aql-invalid",
            Self::QueryTimeout => "query-timeout",
            Self::ValidationFailed => "validation-failed",
            Self::ContentInvalid => "content-invalid",
            Self::Conflict => "conflict",
            Self::VersionConflict => "version-conflict",
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden => "forbidden",
            Self::ProcessingRestricted => "processing-restricted",
            Self::Unavailable => "unavailable",
            Self::AccessRefreshing => "access-refreshing",
            Self::RateLimited => "rate-limited",
            Self::ArchiveInvalid => "archive-invalid",
            Self::SearchUnmapped => "search-unmapped",
            Self::TrcPatientMismatch => "trc-patient-mismatch",
        }
    }

    /// The type's title, the same for every occurrence (RFC 9457 §3.1.3).
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::AqlInvalid => "The AQL query is not valid",
            Self::QueryTimeout => "The query ran longer than the server allows",
            Self::ValidationFailed => "The content fails validation",
            Self::ContentInvalid => "The content cannot be processed",
            Self::Conflict => "The request conflicts with the resource's current state",
            Self::VersionConflict => "The version named is not the latest",
            Self::Unauthenticated => "The request needs credentials",
            Self::Forbidden => "The caller may not perform this operation",
            Self::ProcessingRestricted => "Processing of this record is restricted",
            Self::Unavailable => "The server is temporarily unavailable",
            Self::AccessRefreshing => {
                "The access state the request is judged by is being refreshed"
            }
            Self::RateLimited => "The caller sent more requests than its rate allows",
            Self::ArchiveInvalid => "The archive cannot be loaded",
            Self::SearchUnmapped => "The deployment maps no path for this search",
            Self::TrcPatientMismatch => {
                "No data for the patient of the treatment relationship confirmation"
            }
        }
    }

    /// The status the type answers with.
    #[must_use]
    pub const fn status(self) -> StatusCode {
        match self {
            Self::AqlInvalid | Self::ArchiveInvalid | Self::SearchUnmapped => {
                StatusCode::BAD_REQUEST
            }
            Self::QueryTimeout => StatusCode::REQUEST_TIMEOUT,
            Self::ValidationFailed | Self::ContentInvalid => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Conflict => StatusCode::CONFLICT,
            Self::VersionConflict => StatusCode::PRECONDITION_FAILED,
            Self::Unauthenticated => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::ProcessingRestricted => StatusCode::FORBIDDEN,
            Self::Unavailable | Self::AccessRefreshing => StatusCode::SERVICE_UNAVAILABLE,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::TrcPatientMismatch => StatusCode::NOT_FOUND,
        }
    }

    /// The registered type, or `about:blank` of the kind's status should the
    /// registry not have been built, which the tests rule out.
    fn problem_type(self) -> ProblemType {
        match &*TYPES {
            Ok(types) => types
                .get(self.slug())
                .cloned()
                .unwrap_or_else(|| ProblemType::about_blank(self.status())),
            Err(error) => {
                tracing::error!(%error, "the problem type registry did not build");
                ProblemType::about_blank(self.status())
            }
        }
    }
}

/// The registry of every [`Kind`], built once.
static TYPES: LazyLock<Result<ProblemTypes, ProblemError>> = LazyLock::new(|| {
    let mut types = ProblemTypes::new(BASE)?;
    for kind in Kind::ALL {
        types.define(kind.slug(), kind.title(), kind.status())?;
    }
    Ok(types)
});

/// FerroEHR's problem types, for the served `OpenAPI` document and the book.
///
/// # Errors
///
/// The [`ProblemError`] a definition met, which the tests rule out.
pub fn registry() -> Result<&'static ProblemTypes, &'static ProblemError> {
    TYPES.as_ref()
}

/// The problem details document every FerroEHR error answers with, as the
/// served `OpenAPI` document declares it (RFC 9457 §3.1, §3.2).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[schema(as = Problem)]
pub struct ProblemDocument {
    /// The problem type: a FerroEHR type under [`BASE`], or `about:blank`.
    #[serde(rename = "type")]
    #[schema(rename = "type", example = "about:blank")]
    pub kind: String,
    /// The type's summary; for `about:blank` the status phrase.
    pub title: Option<String>,
    /// The HTTP status of this occurrence.
    pub status: u16,
    /// What helps the client correct this occurrence.
    pub detail: Option<String>,
    /// The server's request id, as a `urn:uuid:` URI.
    pub instance: Option<String>,
    /// `validation-failed`, with `Prefer: return=representation`: every
    /// violation.
    pub errors: Option<Vec<Violation>>,
    /// `aql-invalid`, with `Prefer: return=representation`: where in the AQL
    /// text the refusal points.
    pub position: Option<Position>,
    /// `version-conflict`, with `Prefer: return=representation`: the latest
    /// version of the resource.
    pub current_version: Option<String>,
    /// `archive-invalid`, with `Prefer: return=representation`: the archive
    /// entry or the declared format the load refused.
    pub archive: Option<ArchiveFault>,
    /// `forbidden` for want of a role, with `Prefer: return=representation`:
    /// the role the operation needs, as the site names it.
    pub required_role: Option<String>,
    /// `forbidden` for want of a role, with `Prefer: return=representation`:
    /// the caller's own roles in upper case, empty when they hold none. Compare
    /// them with `required_role` without regard to case.
    pub roles: Option<Vec<String>>,
}

/// What an `archive-invalid` refusal names: the archive entry that cannot be
/// read, or the logical format the manifest declares.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct ArchiveFault {
    /// The entry inside the archive: `manifest.json`, a segment, a blob, or
    /// the container file itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// The logical format the manifest declares, which names no export format.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

/// The source byte range an AQL refusal points at.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct Position {
    /// The first byte of the range.
    pub start: usize,
    /// The byte after the range.
    pub end: usize,
}

/// One validation violation: the RM path and what failed there.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct Violation {
    /// The RM path of the offending node.
    pub path: String,
    /// What the node violates.
    pub detail: String,
}

/// An additional error detail, one extension member of a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    /// `position`: where in the AQL text the refusal points.
    Position(Position),
    /// `errors`: every violation of a validation refusal.
    Errors(Vec<Violation>),
    /// `current_version`: the latest version of the resource a `412` names.
    CurrentVersion(String),
    /// `archive`: the entry or declared format an `archive-invalid` names.
    Archive(ArchiveFault),
    /// `refusal`: the `refused-*` code of the access control terminology the
    /// access evaluator refused under.
    Refusal(&'static str),
    /// `legal_grounds`: the legal grounds the controller rules that refused
    /// name.
    LegalGrounds(Vec<LegalGround>),
    /// `oldest_seq`: the oldest row an outbox still holds, which a `410` of a
    /// feed read from a pruned position names.
    OldestSeq(Option<i64>),
    /// `pruned_through`: the highest row an outbox's prune removed, beside
    /// [`Self::OldestSeq`].
    PrunedThrough(i64),
    /// `required_role`: the role an operation refused for want of it needs,
    /// as the configuration names it.
    RequiredRole(String),
    /// `roles`: the caller's own roles beside [`Self::RequiredRole`], as the
    /// server holds them, in upper case.
    Roles(Vec<String>),
}

impl Detail {
    /// The members of a refusal of the access evaluator under `code`: the
    /// `refusal` member, and the `legal_grounds` member when the refusing
    /// rules name any.
    #[must_use]
    pub fn of_refusal(code: Refusal, legal_grounds: &[DvCodedText]) -> Vec<Self> {
        let mut details = vec![Self::Refusal(code.code())];
        if !legal_grounds.is_empty() {
            details.push(Self::LegalGrounds(
                legal_grounds.iter().map(LegalGround::from).collect(),
            ));
        }
        details
    }

    /// The extension member's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Position(_) => "position",
            Self::Errors(_) => "errors",
            Self::CurrentVersion(_) => "current_version",
            Self::Archive(_) => "archive",
            Self::Refusal(_) => "refusal",
            Self::LegalGrounds(_) => "legal_grounds",
            Self::OldestSeq(_) => "oldest_seq",
            Self::PrunedThrough(_) => "pruned_through",
            Self::RequiredRole(_) => "required_role",
            Self::Roles(_) => "roles",
        }
    }

    /// `problem` with this member.
    fn extend(&self, problem: Problem) -> Result<Problem, ProblemError> {
        match self {
            Self::Position(position) => problem.with_extension(self.name(), position),
            Self::Errors(errors) => problem.with_extension(self.name(), errors),
            Self::CurrentVersion(version) => problem.with_extension(self.name(), version),
            Self::Archive(fault) => problem.with_extension(self.name(), fault),
            Self::Refusal(code) => problem.with_extension(self.name(), code),
            Self::LegalGrounds(grounds) => problem.with_extension(self.name(), grounds),
            Self::OldestSeq(seq) => problem.with_extension(self.name(), seq),
            Self::PrunedThrough(seq) => problem.with_extension(self.name(), seq),
            Self::RequiredRole(role) => problem.with_extension(self.name(), role),
            Self::Roles(roles) => problem.with_extension(self.name(), roles),
        }
    }
}

/// One legal ground a refusing rule names: the `DV_CODED_TEXT`'s
/// terminology, code and text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LegalGround {
    /// The `TERMINOLOGY_ID` value.
    pub terminology: String,
    /// The `code_string`.
    pub code: String,
    /// The text.
    pub value: String,
}

impl From<&DvCodedText> for LegalGround {
    fn from(coded: &DvCodedText) -> Self {
        Self {
            terminology: coded.defining_code.terminology_id.value.clone(),
            code: coded.defining_code.code_string.clone(),
            value: coded.value.clone(),
        }
    }
}

/// One refusal as problem details: the members every request receives, and
/// the extension members a `Prefer: return=representation` request receives
/// beside them.
#[derive(Debug, Clone)]
pub struct Refused {
    problem: Problem,
    details: Vec<Detail>,
    hint: Option<String>,
}

impl Refused {
    /// A refusal of `kind` with `detail`.
    #[must_use]
    pub fn of(kind: Kind, detail: impl Into<String>) -> Self {
        Self {
            problem: Problem::of(&kind.problem_type()).with_detail(detail),
            details: Vec::new(),
            hint: None,
        }
    }

    /// An `about:blank` refusal of `status` with `detail`.
    #[must_use]
    pub fn blank(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            problem: Problem::new(status).with_detail(detail),
            details: Vec::new(),
            hint: None,
        }
    }

    /// This refusal with an additional detail, the extension member a
    /// `Prefer: return=representation` request receives.
    #[must_use]
    pub fn with_detail(mut self, detail: Detail) -> Self {
        self.details.retain(|kept| kept.name() != detail.name());
        self.details.push(detail);
        self
    }

    /// This refusal with `hint` after its detail for a request that did not
    /// prefer the representation, telling the client how to receive the
    /// additional details it was not sent.
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The status the refusal answers with.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.problem.status()
    }

    /// The problem as `instance` and the preference choose it.
    pub(crate) fn render(&self, request_id: Option<&str>, representation: bool) -> Problem {
        let mut problem = self.problem.clone();
        if let Some(id) = request_id {
            problem = problem.with_request_id(id);
        }
        if !representation && let Some(hint) = &self.hint {
            let detail = match self.problem.detail() {
                Some(detail) => format!("{detail}; {hint}"),
                None => hint.clone(),
            };
            problem = problem.with_detail(detail);
        }
        if representation {
            for detail in &self.details {
                problem = match detail.extend(problem.clone()) {
                    Ok(extended) => extended,
                    Err(error) => {
                        tracing::error!(%error, member = detail.name(), "a problem detail was dropped");
                        problem
                    }
                };
            }
        }
        problem
    }

    /// The response: the problem without its additional details, marked so
    /// [`finish`] can write it for the request.
    #[must_use]
    pub fn into_response(self) -> Response {
        let mut response = self.render(None, false).into_response();
        response.extensions_mut().insert(self);
        response
    }
}

/// The version an `ETag` names, read by [`entity_tag_value`], or `None` for an
/// empty one.
fn version_of(etag: &HeaderValue) -> Option<String> {
    let value = entity_tag_value(etag.to_str().ok()?);
    (!value.is_empty()).then(|| value.into_owned())
}

/// The FHIR base under the REST root, whose routes answer an
/// `OperationOutcome`; `None` when the FHIR routes are not built.
#[derive(Debug, Clone, Default)]
pub struct FhirBase(Option<std::sync::Arc<str>>);

impl FhirBase {
    /// The FHIR base `{rest_root}/fhir/r4`, when the FHIR routes are built.
    #[must_use]
    pub fn of(rest_root: &str) -> Self {
        if cfg!(feature = "fhir") {
            Self(Some(std::sync::Arc::from(format!(
                "{rest_root}{}",
                crate::api::FHIR_PREFIX
            ))))
        } else {
            Self(None)
        }
    }

    /// Whether `path` is the FHIR base or under it.
    fn covers(&self, path: &str) -> bool {
        self.0.as_deref().is_some_and(|base| {
            path.strip_prefix(base)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

/// The refusal on a FHIR route: an `OperationOutcome` (FHIR R4 `http.html`).
#[cfg(feature = "fhir")]
fn outcome(status: StatusCode, detail: &str) -> Response {
    crate::extensions::fhir::refusal_outcome(status, detail)
}

/// Without the FHIR routes no path is under the FHIR base.
#[cfg(not(feature = "fhir"))]
fn outcome(status: StatusCode, detail: &str) -> Response {
    Refused::blank(status, detail)
        .render(None, false)
        .into_response()
}

/// A refusal or panic the family stack writes, for `uri`: an
/// `OperationOutcome` under the FHIR base, else a problem with the stack's
/// reason as the detail and the request id as the instance.
#[must_use]
pub fn stack_answer(
    fhir: &FhirBase,
    uri: &http::Uri,
    request_id: &str,
    status: StatusCode,
    reason: &str,
) -> Response {
    if fhir.covers(uri.path()) {
        return outcome(status, reason);
    }
    let refused = match status {
        StatusCode::SERVICE_UNAVAILABLE => Refused::of(Kind::Unavailable, reason),
        StatusCode::TOO_MANY_REQUESTS => Refused::of(Kind::RateLimited, reason),
        _ => Refused::blank(status, reason),
    };
    refused.render(Some(request_id), false).into_response()
}

/// The middleware over every FerroEHR route that writes each [`Refused`]
/// response for its request.
///
/// The stack sets the request id as the `instance`, and a request that
/// prefers the representation receives the additional details.
///
/// A `412` that carries the latest version in its `ETag` (ITS-REST
/// `Requests_and_responses.md` §If-Match and accidental overwrites) names it
/// as `current_version` too. On a route under the FHIR base the refusal is
/// an `OperationOutcome`.
pub async fn finish(State(fhir): State<FhirBase>, request: Request, next: Next) -> Response {
    let representation = prefers(request.headers(), Preference::Representation);
    let fhir = fhir.covers(request.uri().path());
    let mut response = next.run(request).await;
    let Some(refused) = response.extensions_mut().remove::<Refused>() else {
        return response;
    };
    let mut refused = refused;
    if response.status() == StatusCode::PRECONDITION_FAILED
        && let Some(version) = response.headers().get(header::ETAG).and_then(version_of)
    {
        refused = refused.with_detail(Detail::CurrentVersion(version));
    }
    let (mut parts, _body) = response.into_parts();
    let rendered = if fhir {
        outcome(parts.status, refused.problem.detail().unwrap_or_default())
    } else {
        refused.render(None, representation).into_response()
    };
    let (rendered_parts, body) = rendered.into_parts();
    for name in [header::CONTENT_TYPE, header::CONTENT_LENGTH] {
        parts.headers.remove(&name);
        if let Some(value) = rendered_parts.headers.get(&name) {
            parts.headers.insert(name, value.clone());
        }
    }
    if representation && !fhir {
        parts.headers.insert(
            PREFERENCE_APPLIED,
            HeaderValue::from_static(AppliedPreference::Representation.token()),
        );
    }
    Response::from_parts(parts, body)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "wire assertions are raw JSON by the testing rule (.claude/rules/testing.md \
              §Test-fixture construction)"
)]
mod tests {
    use http::{HeaderValue, StatusCode};

    use super::{BASE, Detail, Kind, Refused, Violation, registry, version_of};

    #[test]
    fn every_kind_is_registered_under_the_book_page() {
        let types = registry().expect("the registry builds");
        for kind in Kind::ALL {
            let defined = types.get(kind.slug()).expect("the kind is defined");
            assert_eq!(format!("{BASE}{}", kind.slug()), defined.uri());
            assert_eq!(Some(kind.title()), defined.title());
            assert_eq!(kind.status(), defined.status());
        }
        assert_eq!(Kind::ALL.len(), types.iter().count());
    }

    /// The book page every type URI resolves to documents each type, under
    /// the anchor of its slug, with its status and title (RFC 9457 §4).
    #[test]
    fn the_book_documents_every_kind() {
        let page = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../website/book/src/using-the-api/problems.md"
        ))
        .expect("the problem types page");
        for kind in Kind::ALL {
            let heading = format!("## `{}`", kind.slug());
            let section = page
                .split("\n## ")
                .find(|section| format!("## {section}").starts_with(&heading))
                .unwrap_or_else(|| panic!("no section {heading}"));
            let status = kind.status();
            assert!(
                section.contains(&format!(
                    "`{} {}`",
                    status.as_u16(),
                    status.canonical_reason().unwrap_or_default()
                )) || section.contains(&format!("`{} ", status.as_u16())),
                "{heading} names its status"
            );
            assert!(
                section.replace('\n', " ").contains(kind.title()),
                "{heading} names its title"
            );
        }
    }

    #[test]
    fn an_etag_names_its_version() {
        let uid = "8849182c-82ad-4088-a07f-48ead4180515::openEHRSys.example.com::2";
        for etag in [format!("W/\"{uid}\""), format!("\"{uid}\""), uid.to_owned()] {
            let value = HeaderValue::from_str(&etag).expect("a header value");
            assert_eq!(
                Some(uid.to_owned()),
                version_of(&value),
                "each ETag form names its version"
            );
        }
    }

    #[test]
    fn the_additional_details_need_the_preference() {
        let refused = Refused::of(Kind::ValidationFailed, "the content fails validation")
            .with_detail(Detail::Errors(vec![Violation {
                path: "/a".to_owned(),
                detail: "b".to_owned(),
            }]));
        let id = "67e55044-10b1-426f-9247-bb680e5fe0c8";
        let minimal = refused.render(Some(id), false).to_json();
        assert_eq!(
            serde_json::json!({
                "type": format!("{BASE}validation-failed"),
                "title": "The content fails validation",
                "status": 422,
                "detail": "the content fails validation",
                "instance": format!("urn:uuid:{id}"),
            }),
            minimal
        );
        let full = refused.render(Some(id), true).to_json();
        assert_eq!(
            serde_json::json!([{"path": "/a", "detail": "b"}]),
            full["errors"]
        );
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    }

    #[test]
    fn the_hint_reaches_only_a_request_without_the_preference() {
        let refused = Refused::of(Kind::ValidationFailed, "the content fails validation")
            .with_hint("send the preference");
        assert_eq!(
            serde_json::json!("the content fails validation; send the preference"),
            refused.render(None, false).to_json()["detail"]
        );
        assert_eq!(
            serde_json::json!("the content fails validation"),
            refused.render(None, true).to_json()["detail"]
        );
    }
}
