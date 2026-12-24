// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! HTTP dispatch for the RESTful-ATNA **ITI-81** retrieval,
//! `GET /fhir/r4/AuditEvent`, over the local Audit Record Repository.
//!
//! The same search is served by `POST /fhir/r4/AuditEvent/_search` (FHIR R4
//! `http.html#search`).
//!
//! No openEHR spec governs this — our own extension, excluded from the
//! ITS-REST drift check. The route realizes IHE ITI TF-2 transaction ITI-81
//! (Retrieve ATNA Audit Event). FHIR R4 resource mapping is not served here.
//!
//! The route is gated by the local store (`[audit.store]`) and answers `404` as
//! an `OperationOutcome` when it is off. Every error on this surface is a FHIR
//! `OperationOutcome` rather than problem details: this is a FHIR
//! boundary.

use std::borrow::Cow;

use axum::Json;
use axum::response::{IntoResponse, Response};
use fhir_search::token;
use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use ihe_atna::retrieve::Criterion;
use ihe_atna::retrieve::Query;
use ihe_atna::retrieve::Value;
use ihe_atna::retrieve::bundle::{IssueType, Match, refusal, searchset};
use ihe_atna::retrieve::date::Bound;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use ferroehr::error::ServiceError;
use ferroehr::party_binding::grants::capabilities::Capabilities;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::system_log::store::record_read::RecordId;
use ferroehr::system_log::store::{AuditCriterion, AuditElement, AuditToken, AuditTokenSystem};

use crate::api::{RequestParts, guarded_handler};
use crate::extensions::access::authz::roles::RbacDecision;
use crate::overview::error::RestError;
use crate::state::AppState;

/// FHIR R4 media type for the `Bundle` / `OperationOutcome` responses.
const FHIR_JSON: &str = "application/fhir+json";

/// The ITI-81 route as a native `utoipa-axum` router (its path carries
/// `/fhir/r4` and is nested under the REST root, beside the openEHR base path).
/// Served through [`guarded_dispatch`](crate::api::guarded_dispatch).
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(audit_event_search))
        .routes(routes!(audit_event_search_form))
        .routes(routes!(audit_event_read))
}

guarded_handler! {
    /// The RESTful-ATNA **ITI-81 Retrieve ATNA Audit Event** transaction
    /// (`GET /fhir/r4/AuditEvent`): a FHIR search over the local Audit Record
    /// Repository, returning a `searchset` Bundle of stored FHIR R4 `AuditEvent`
    /// documents (IHE BALP shape). Gated by the local store (`[audit.store]`; 404
    /// when off) and admin-only under RBAC (the node's security log is an operator
    /// surface). `ihe-atna` reads the query: at least one `date` is required
    /// (`RESTful` ATNA §3.81.4.1.2.1), and `patient`, `agent`, `entity` (or their
    /// `.identifier` forms), `outcome`, `action`, `_count`, `_offset` and
    /// `_total` are applied; a parameter the store cannot apply is a `400` `not-supported`,
    /// and one `ihe-atna` does not know is ignored (§3.81.4.1.3).
    ///
    /// OUR OWN EXTENSION as far as openEHR is concerned — no openEHR spec governs
    /// this: the ITS-REST resource set defines no audit-retrieval endpoint. Its
    /// basis is IHE ITI TF-2, transaction **ITI-81 (Retrieve ATNA Audit Event)**,
    /// whose RESTful-ATNA option this realizes over the local Audit Record
    /// Repository.
    #[utoipa::path(
        get, path = "/fhir/r4/AuditEvent", tag = "audit",
        params(
            ("date" = Vec<String>, Query, description = "Required, at least one (RESTful ATNA §3.81.4.1.2.1): event-time bounds, FHIR date values with the `eq`, `gt`, `lt`, `ge`, `le`, `sa` or `eb` prefix (e.g. `date=ge2026-07-01&date=le2026-07-18T00:00:00Z`)."),
            ("patient" = Option<String>, Query, description = "The recorded patient (EHR subject) id. Required for a caller whose access comes from a `read_subject_audit` grant, which reads the log for one subject at a time."),
            ("agent" = Option<String>, Query, description = "The authenticated principal."),
            ("entity" = Option<String>, Query, description = "The touched resource id."),
            ("outcome" = Option<String>, Query, description = "The outcome indicator: 0, 4, 8 or 12."),
            ("action" = Option<String>, Query, description = "The action code: C, R, U, D or E."),
            ("_count" = Option<i64>, Query, description = "Page size (default 50, max 1000)."),
            ("_offset" = Option<i64>, Query, description = "Page offset."),
            ("_total" = Option<String>, Query, description = "`accurate` or `estimate` counts every match into `Bundle.total`; `none` or no `_total` serves the page without it (FHIR R4 Search §3.1.1.5.2). The `next` link says whether another page follows either way.")
        ),
        responses(
            (status = 200, description = "A FHIR searchset Bundle of AuditEvent resources.", content_type = "application/fhir+json"),
            (status = 400, description = "No `date`, a malformed search parameter (`invalid`), or one the local store cannot apply (`not-supported`), as an OperationOutcome.", content_type = "application/fhir+json"),
            (status = 403, description = "Caller lacks the admin role, or holds only a `read_subject_audit` grant and named no `patient` (OperationOutcome).", content_type = "application/fhir+json"),
            (status = 404, description = "The local audit record repository is disabled (OperationOutcome). With authentication enabled, an unauthenticated request to a disabled group is answered `401` first (the group gate sits behind authentication).", content_type = "application/fhir+json")
        )
    )]
    audit_event_search => |state, parts| async move {
        Ok(audit_search(&state, Ok(parts.query.as_deref().unwrap_or_default().into())).await)
    }
}

guarded_handler! {
    /// The audit search by `POST` (`POST /fhir/r4/AuditEvent/_search`): the
    /// search of `GET /fhir/r4/AuditEvent`, with its parameters in the body, so
    /// that a patient does not stand in the request line. A parameter in the
    /// address has the same meaning as one in the body, and one in both is
    /// repeated. The access rules, the answer, the refusals and the access
    /// record are those of the `GET`.
    ///
    /// The `self` and `next` links of the Bundle express the search as an
    /// address, so they carry its parameters. Page a search by `POST` with
    /// `_offset` in the body, and the patient stays out of the request line.
    ///
    /// OUR OWN EXTENSION as far as openEHR is concerned: no openEHR spec governs
    /// this. IHE ITI-81 names the `GET` alone (`RESTful` ATNA §3.81.4.1.2); the
    /// `POST` is FHIR R4's, whose servers that support search "SHALL also
    /// support a POST based search" (`http.html#search`).
    #[utoipa::path(
        post, path = "/fhir/r4/AuditEvent/_search", tag = "audit",
        request_body(
            content = String,
            content_type = "application/x-www-form-urlencoded",
            description = "The search parameters of `GET /fhir/r4/AuditEvent`, form-encoded. At least one `date` is required, here or in the address.",
            example = "date=ge2026-07-01&patient=patient-42"
        ),
        responses(
            (status = 200, description = "A FHIR searchset Bundle of AuditEvent resources.", content_type = "application/fhir+json"),
            (status = 400, description = "No `date`, a malformed search parameter or body (`invalid`), or a parameter the local store cannot apply (`not-supported`), as an OperationOutcome.", content_type = "application/fhir+json"),
            (status = 403, description = "Caller lacks the admin role, or holds only a `read_subject_audit` grant and named no `patient` (OperationOutcome).", content_type = "application/fhir+json"),
            (status = 404, description = "The local audit record repository is disabled (OperationOutcome). With authentication enabled, an unauthenticated request to a disabled group is answered `401` first (the group gate sits behind authentication).", content_type = "application/fhir+json"),
            (status = 415, description = "The body is not `application/x-www-form-urlencoded` (OperationOutcome).", content_type = "application/fhir+json")
        )
    )]
    audit_event_search_form as "audit_event_search" => |state, parts| async move {
        Ok(audit_search(&state, posted_query(&parts)).await)
    }
}

/// The media type of a search sent by `POST` (FHIR R4 `http.html#search`).
const FORM: &str = "application/x-www-form-urlencoded";

/// The query of a search sent by `POST`: the parameters of the address, then
/// those of the body.
///
/// NOTE: FHIR R4 `http.html#search`, a parameter has "the same meaning in either place", and
/// one in both places "is the same as repeating" it.
fn posted_query(parts: &RequestParts) -> Result<Cow<'_, str>, Refused> {
    let address = parts.query.as_deref().unwrap_or_default();
    if parts.body.is_empty() {
        return Ok(address.into());
    }
    let form = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(FORM));
    if !form {
        return Err(Refused::MediaType);
    }
    // NOTE: WHATWG URL §application/x-www-form-urlencoded serializing writes ASCII without spaces
    // or controls, so the query it gives is also the address the Bundle's links name.
    let body = std::str::from_utf8(&parts.body)
        .ok()
        .filter(|body| body.bytes().all(|b| b.is_ascii_graphic() && b != b'#'))
        .ok_or_else(|| Refused::Invalid(format!("the body is not {FORM}")))?;
    Ok(if address.is_empty() {
        body.into()
    } else {
        format!("{address}&{body}").into()
    })
}

/// The ITI-81 retrieval over the local Audit Record Repository, by the
/// `query` of a `GET` or a `POST`; one that cannot be read is refused once the
/// caller may read the log.
async fn audit_search(state: &AppState, query: Result<Cow<'_, str>, Refused>) -> Response {
    // Gate 1, and it must stay FIRST: authorization precedes availability, or the
    // resource's state becomes a side channel for a caller who may not read this
    // surface at all (#2070). The trail is the node's security-surveillance
    // record (IHE ITI TF-1 §9): the unscoped retrieval is admin-only, and the
    // one narrower grant, `read_subject_audit` in the CDR, reads it for ONE
    // subject (the `patient` parameter) so a portal serving GDPR Art. 15 / EHDS
    // Art. 9 never holds an admin credential (#3240, #5521). No openEHR spec
    // governs it.
    let mut subject_scoped = false;
    if let Some(reason) = admin_refused(state) {
        if Capabilities::current().holds(Operation::ReadSubjectAudit) {
            subject_scoped = true;
        } else {
            return operation_outcome(StatusCode::FORBIDDEN, IssueType::Forbidden, &reason);
        }
    }
    // Gate 2: the local store must be on.
    if !state.backend().audit_search_enabled() {
        return operation_outcome(
            StatusCode::NOT_FOUND,
            IssueType::NotSupported,
            "the local audit record repository is disabled ([audit.store])",
        );
    }

    let (query, filter) = match query.and_then(|query| {
        let filter = audit_filter(&query)?;
        Ok((query, filter))
    }) {
        Ok(read) => read,
        Err(Refused::MediaType) => {
            return operation_outcome(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                IssueType::NotSupported,
                &format!("a search by POST carries its parameters as {FORM}"),
            );
        }
        Err(Refused::Invalid(message)) => {
            return operation_outcome(StatusCode::BAD_REQUEST, IssueType::Invalid, &message);
        }
        Err(Refused::NotSupported(message)) => {
            return operation_outcome(StatusCode::BAD_REQUEST, IssueType::NotSupported, &message);
        }
    };
    // The subject-scoped grant is exactly that: a retrieval that names no
    // subject would be the unscoped one, which this grant does not give.
    if subject_scoped && filter.patient.is_none() {
        return operation_outcome(
            StatusCode::FORBIDDEN,
            IssueType::Forbidden,
            "a read_subject_audit grant reads the access log for one subject at a time: \
             the `patient` parameter is required (the unscoped retrieval needs the admin role)",
        );
    }
    match searched(state, subject_scoped, &filter.store).await {
        Ok(page) => {
            let (mut resp, result_count) = page_response(&filter, &query, page);
            // Reading a person's access log is itself an access about that
            // person: the record of this call names whose log was read and how
            // many records it served, and it writes an access-log entry naming
            // the read of the log by its search (DICOM PS3.15 A.5.3.2 "Audit
            // Log Used", `docs/specs/dicom-ps3-15/`).
            resp.extensions_mut()
                .insert(crate::system_log::middleware::AuditObject {
                    ehr_id: None,
                    uid: filter.patient.as_ref().map(|p| format!("audit-log:{p}")),
                    result_count: Some(result_count),
                    domain: Some(ferroehr::system_log::event::AccessDomain::System),
                    query: Some(ferroehr::system_log::event::QueryNaming::of(
                        ferroehr::access_log::entry::LOG_SEARCH,
                        &query,
                        None,
                    )),
                    entry: ferroehr::system_log::event::EntryScope::LogRead,
                    ..crate::system_log::middleware::AuditObject::default()
                });
            resp
        }
        Err(e) => service_error_outcome(e),
    }
}

/// Why the caller is refused the admin role, when RBAC is on and refuses it.
fn admin_refused(state: &AppState) -> Option<String> {
    let authz = state.authz()?;
    let rbac = authz.rbac()?;
    let roles =
        crate::extensions::access::authn::current_principal().map_or_default(|p| p.roles.clone());
    match rbac.decide(
        crate::extensions::access::authz::classify::OperationClass::Admin,
        &roles,
    ) {
        RbacDecision::Deny(denial) => Some(denial.reason),
        RbacDecision::Allow => None,
    }
}

guarded_handler! {
    /// The FHIR R4 **read** of one `AuditEvent` (`GET /fhir/r4/AuditEvent/{id}`):
    /// the record of the local Audit Record Repository the id names, as the
    /// ITI-81 search serves it. Gated by the local store (`[audit.store]`; 404
    /// when off) and admin-only under RBAC, as the search; the read writes an
    /// access record naming the record it served.
    ///
    /// OUR OWN EXTENSION as far as openEHR is concerned: no openEHR spec governs
    /// this. IHE ITI TF-2 §3.81 names the search alone and leaves the read to
    /// the FHIR base: FHIR R4 `RESTful` API `read` (`http.html#read`), whose
    /// `404` answers an id no record carries.
    #[utoipa::path(
        get, path = "/fhir/r4/AuditEvent/{id}", tag = "audit",
        params(
            ("id" = String, Path, description = "The record's logical id, as `AuditEvent.id` of the ITI-81 search carries it.")
        ),
        responses(
            (status = 200, description = "The AuditEvent resource.", content_type = "application/fhir+json"),
            (status = 403, description = "Caller lacks the admin role (OperationOutcome).", content_type = "application/fhir+json"),
            (status = 404, description = "No record carries the id, or the local audit record repository is disabled (OperationOutcome).", content_type = "application/fhir+json")
        )
    )]
    audit_event_read => |state, parts| async move { Ok(audit_read(&state, &parts).await) }
}

/// `GET /fhir/r4/AuditEvent/{id}`: the FHIR R4 read of one record.
async fn audit_read(state: &AppState, parts: &RequestParts) -> Response {
    // NOTE: #2070, authorization precedes availability, as on the search.
    if let Some(reason) = admin_refused(state) {
        return operation_outcome(StatusCode::FORBIDDEN, IssueType::Forbidden, &reason);
    }
    if !state.backend().audit_search_enabled() {
        return operation_outcome(
            StatusCode::NOT_FOUND,
            IssueType::NotSupported,
            "the local audit record repository is disabled ([audit.store])",
        );
    }
    let unknown = || {
        operation_outcome(
            StatusCode::NOT_FOUND,
            IssueType::NotFound,
            "no audit record carries this id",
        )
    };
    let Some(Ok(id)) = parts.path.get("id").map(|id| id.parse::<RecordId>()) else {
        return unknown();
    };
    match state.backend().audit_event_read(id).await {
        Ok(Some(record)) => {
            let mut resp = fhir_json(StatusCode::OK, &record.document);
            // NOTE: DICOM PS3.15 A.5.3.2 "Audit Log Used", reading a record of the log is an access
            // to the log, recorded with the EHR the record is about.
            resp.extensions_mut()
                .insert(crate::system_log::middleware::AuditObject {
                    ehr_id: record.ehr_id,
                    uid: Some(format!("AuditEvent/{id}")),
                    result_count: Some(1),
                    domain: Some(ferroehr::system_log::event::AccessDomain::System),
                    entry: ferroehr::system_log::event::EntryScope::LogRead,
                    ..crate::system_log::middleware::AuditObject::default()
                });
            resp
        }
        Ok(None) => unknown(),
        Err(e) => service_error_outcome(e),
    }
}

/// The `searchset` response of `page` for the ITI-81 `query`, and the number
/// of records its access record names: the total when counted, else the
/// records served.
fn page_response(
    filter: &Filter,
    query: &str,
    page: ferroehr::system_log::store::AuditPage,
) -> (Response, u64) {
    let ferroehr::system_log::store::AuditPage {
        total,
        documents,
        more,
    } = page;
    let served = u64::try_from(documents.len()).unwrap_or(u64::MAX);
    let matches = if filter.total_only {
        Vec::new()
    } else {
        documents
            .into_iter()
            .map(|resource| Match {
                full_url: None,
                resource,
            })
            .collect()
    };
    let self_url = format!("AuditEvent?{query}");
    let offset = u64::try_from(filter.store.offset).unwrap_or(0);
    let next_url = (!filter.total_only && more).then(|| {
        format!(
            "AuditEvent?{}",
            with_offset(query, offset.saturating_add(served))
        )
    });
    let mut bundle = searchset(
        total.map_or(0, |total| u32::try_from(total).unwrap_or(u32::MAX)),
        &self_url,
        next_url.as_deref(),
        matches,
    );
    // NOTE: FHIR R4 Search §3.1.1.5.2, `Bundle.total` is optional and `_total` asks for it.
    if total.is_none() {
        bundle.total = None;
    }
    let counted = total.map_or(served, |total| u64::try_from(total).unwrap_or(0));
    (fhir_json(StatusCode::OK, &bundle), counted)
}

/// The store search of `filter`: the person's own trail for a subject-scoped
/// read, every record for the controller's.
async fn searched(
    state: &AppState,
    subject_scoped: bool,
    filter: &ferroehr::system_log::store::AuditSearchFilter,
) -> Result<ferroehr::system_log::store::AuditPage, ServiceError> {
    // NOTE: EHDS Art. 9 and Art. 3(3), the subject-scoped read is the person's own trail, which
    // leaves out the records about data held from them until it is released or expires.
    if subject_scoped {
        state.backend().person_audit_event_search(filter).await
    } else {
        state.backend().audit_event_search(filter).await
    }
}

/// Why a query is refused.
enum Refused {
    /// The body of a `POST` is no form.
    MediaType,
    /// The query does not read (`invalid`).
    Invalid(String),
    /// The query asks for a criterion the local store does not apply
    /// (`not-supported`).
    NotSupported(String),
}

/// The store filter of one query, and what the handler reads beside it.
struct Filter {
    store: ferroehr::system_log::store::AuditSearchFilter,
    patient: Option<String>,
    total_only: bool,
}

/// The largest page served; no specification governs it: our own design (FHIR
/// R4 Search §3.1.1.5.3 lets a server return fewer than `_count`).
const MAX_COUNT: i64 = 1000;

/// The `outcome` code system (FHIR R4 `AuditEvent.outcome`).
const OUTCOME_SYSTEM: &str = "http://hl7.org/fhir/audit-event-outcome";

/// The `action` code system (FHIR R4 `AuditEvent.action`).
const ACTION_SYSTEM: &str = "http://hl7.org/fhir/audit-event-action";

/// Reads the ITI-81 query with `ihe-atna` and turns it into the store
/// filter.
///
/// `ihe-atna` refuses a query with no `date` (`RESTful` ATNA
/// §3.81.4.1.2.1), a modifier, and a value outside its form. A `date` value
/// with no time is read in UTC, the zone the store records in (FHIR R4 Search
/// §3.1.1.4.7 has a server assume its own zone).
fn audit_filter(raw: &str) -> Result<Filter, Refused> {
    let query = Query::parse(raw)
        .map_err(|e| Refused::Invalid(ferroehr::error::ErrorChain::new(&e).to_string()))?;
    let mut store = ferroehr::system_log::store::AuditSearchFilter {
        // NOTE: the page size when the query names none, our own design.
        count: 50,
        ..Default::default()
    };
    for date in query.dates() {
        match date
            .bounds(&jiff::tz::TimeZone::UTC)
            .map_err(|e| Refused::Invalid(format!("a `date` value is refused: {e}")))?
        {
            Bound::Within { from, until } => {
                if let Some(from) = from {
                    store.from = Some(store.from.map_or(from, |held| held.max(from)));
                }
                if let Some(until) = until {
                    store.until = Some(store.until.map_or(until, |held| held.min(until)));
                }
            }
            // NOTE: FHIR R4 Search §3.1.1.4.7: a range past the last instant holds no record, so
            // the lower bound moves past every instant the store can hold.
            Bound::Empty => store.from = Some(jiff::Timestamp::MAX),
            Bound::Outside { .. } => {
                return Err(Refused::NotSupported(
                    "the `ne` prefix of `date` is not supported by this repository".to_owned(),
                ));
            }
        }
    }
    for criterion in query.all_criteria() {
        store.criteria.push(criterion_of(criterion)?);
    }
    let patient = sole_patient(&query);
    // NOTE: our own design: `recorded_at` keeps microseconds, so a bound finer than that is
    // widened to the microsecond that holds it, never narrowed past a stored record.
    store.from = store
        .from
        .map(|from| to_micros(from, jiff::RoundMode::Floor));
    if let Some(until) = store.until {
        let rounded = to_micros(until, jiff::RoundMode::Ceil);
        store.until_inclusive = rounded != until;
        store.until = Some(rounded);
    }
    let total_only = query.count() == Some(0);
    store.total = total_only || counted(raw)?;
    if let Some(count) = query.count().filter(|count| *count > 0) {
        store.count = i64::from(count).min(MAX_COUNT);
    }
    if let Some(offset) = query.offset() {
        store.offset = i64::try_from(offset)
            .map_err(|_overflow| Refused::Invalid("`_offset` is out of range".to_owned()))?;
    }
    Ok(Filter {
        store,
        patient,
        total_only,
    })
}

/// Whether the query asks for every match to be counted: `_total=accurate`
/// or `estimate` (FHIR R4 Search §3.1.1.5.2). `none`, or no `_total`, counts
/// nothing; the page then says only whether another follows. A value outside
/// the three is refused. `ihe-atna` lists `_total` among the parameters it
/// ignores, so its value is read here.
fn counted(query: &str) -> Result<bool, Refused> {
    let mut counted = false;
    for pair in query.split('&') {
        let Some(value) = pair.strip_prefix("_total=") else {
            continue;
        };
        counted = match value {
            "accurate" | "estimate" => true,
            "none" => false,
            other => {
                return Err(Refused::Invalid(format!(
                    "invalid `_total` `{other}` (expected none, estimate or accurate)"
                )));
            }
        };
    }
    Ok(counted)
}

/// The store criterion of one parameter of `RESTful` ATNA §3.81.4.1.2.2:
/// any of its values matches, and a repeated parameter is one more criterion
/// every record must also match (FHIR R4 Search §3.1.1.3).
fn criterion_of(criterion: &Criterion) -> Result<AuditCriterion, Refused> {
    let code = criterion.parameter().code();
    let values = criterion.any_of();
    let texts = || -> Vec<String> {
        values
            .iter()
            .filter_map(|value| match value {
                Value::Reference(text) | Value::String(text) | Value::Uri(text) => {
                    Some(text.clone())
                }
                Value::Token(_) => None,
            })
            .collect()
    };
    let element = |element: AuditElement| -> Result<AuditCriterion, Refused> {
        let tokens = values
            .iter()
            .map(|value| match value {
                Value::Token(token) => Ok(AuditToken {
                    system: match token.system() {
                        token::System::Any => AuditTokenSystem::Any,
                        token::System::Absent => AuditTokenSystem::Absent,
                        token::System::Is(system) => AuditTokenSystem::Named(system.to_owned()),
                    },
                    code: token.code().map(str::to_owned),
                }),
                Value::Reference(_) | Value::String(_) | Value::Uri(_) => {
                    Err(Refused::Invalid(format!("`{code}` is not a token")))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AuditCriterion::Element(element, tokens))
    };
    match code {
        "patient" => Ok(AuditCriterion::Patient(texts())),
        "agent" => Ok(AuditCriterion::Agent(texts())),
        "entity" => Ok(AuditCriterion::Entity(texts())),
        "address" => Ok(AuditCriterion::Address(texts())),
        "patient.identifier" => element(AuditElement::PatientIdentifier),
        "agent.identifier" => element(AuditElement::AgentIdentifier),
        "entity.identifier" => element(AuditElement::EntityIdentifier),
        "source.identifier" => element(AuditElement::SourceIdentifier),
        "entity-type" => element(AuditElement::EntityType),
        "entity-role" => element(AuditElement::EntityRole),
        "type" => element(AuditElement::Type),
        "subtype" => element(AuditElement::Subtype),
        "outcome" => values
            .iter()
            .map(|value| {
                let outcome = token_code(code, value, OUTCOME_SYSTEM)?;
                outcome
                    .parse::<i16>()
                    .ok()
                    .filter(|o| [0, 4, 8, 12].contains(o))
                    .ok_or_else(|| {
                        Refused::Invalid(format!(
                            "invalid `outcome` `{outcome}` (expected 0, 4, 8 or 12)"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(AuditCriterion::Outcome),
        "action" => values
            .iter()
            .map(|value| {
                let action = token_code(code, value, ACTION_SYSTEM)?;
                if ["C", "R", "U", "D", "E"].contains(&action.as_str()) {
                    Ok(action)
                } else {
                    Err(Refused::Invalid(format!(
                        "invalid `action` `{action}` (expected C, R, U, D or E)"
                    )))
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(AuditCriterion::Action),
        other => Err(Refused::NotSupported(format!(
            "the search parameter `{other}` is not supported by this repository"
        ))),
    }
}

/// The one patient the query is held to, which a `read_subject_audit` grant
/// requires and the access record names: the single value of the single
/// `patient` or `patient.identifier` parameter, a token naming no system.
fn sole_patient(query: &Query) -> Option<String> {
    let mut named = query.all_criteria().iter().filter(|criterion| {
        matches!(
            criterion.parameter().code(),
            "patient" | "patient.identifier"
        )
    });
    let criterion = named.next()?;
    if named.next().is_some() {
        return None;
    }
    match criterion.any_of() {
        [Value::Reference(text) | Value::String(text) | Value::Uri(text)] => Some(text.clone()),
        [Value::Token(token)] if !matches!(token.system(), token::System::Is(_)) => {
            token.code().map(str::to_owned)
        }
        _ => None,
    }
}

/// `at` rounded to the microsecond by `mode`; `at` itself when the rounding
/// overflows.
fn to_micros(at: jiff::Timestamp, mode: jiff::RoundMode) -> jiff::Timestamp {
    at.round(
        jiff::TimestampRound::new()
            .smallest(jiff::Unit::Microsecond)
            .mode(mode),
    )
    .unwrap_or(at)
}

/// The code of a token value, which names no system or `system` (any system
/// when `system` is empty).
fn token_code(code: &str, value: &Value, system: &str) -> Result<String, Refused> {
    let Value::Token(token) = value else {
        return Err(Refused::Invalid(format!("`{code}` is not a token")));
    };
    let system_ok = match token.system() {
        token::System::Any | token::System::Absent => true,
        token::System::Is(named) => !system.is_empty() && named == system,
    };
    if !system_ok {
        return Err(Refused::NotSupported(format!(
            "`{code}` with a code system is not supported by this repository"
        )));
    }
    token.code().map(str::to_owned).ok_or_else(|| {
        Refused::NotSupported(format!(
            "`{code}` with no code is not supported by this repository"
        ))
    })
}

/// `query` with its `_offset` set to `offset`, for the `next` link.
fn with_offset(query: &str, offset: u64) -> String {
    let mut pairs: Vec<String> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.starts_with("_offset="))
        .map(str::to_owned)
        .collect();
    pairs.push(format!("_offset={offset}"));
    pairs.join("&")
}

/// Render a FHIR resource as `application/fhir+json`.
fn fhir_json<T: serde::Serialize>(status: StatusCode, body: &T) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(FHIR_JSON));
    resp
}

/// A FHIR `OperationOutcome` response of one `error` issue, written by
/// `ihe-atna`, with the given status.
fn operation_outcome(status: StatusCode, code: IssueType, diagnostics: &str) -> Response {
    fhir_json(status, &refusal(code, diagnostics))
}

/// Map a [`ServiceError`] to a FHIR `OperationOutcome`, reusing the maintained
/// error table ([`RestError`]) for the status and surfacing its client-visible
/// detail in `diagnostics`.
fn service_error_outcome(e: ServiceError) -> Response {
    let refused = RestError::from(e);
    let status = refused.status();
    let message = crate::overview::error::detail_of(refused.error());
    let mut response = operation_outcome(status, issue_type(status), &message);
    // NOTE: RFC 9110 §10.2.3, a 503 here is transient, as every other 503 of the server says.
    if status == StatusCode::SERVICE_UNAVAILABLE {
        response
            .headers_mut()
            .insert(http::header::RETRY_AFTER, HeaderValue::from_static("1"));
    }
    response
}

/// A refusal written outside this module on a FHIR route, such as the
/// authentication layer's `401`, as an `OperationOutcome` of `status`.
pub(crate) fn refusal_outcome(status: StatusCode, diagnostics: &str) -> Response {
    operation_outcome(status, issue_type(status), diagnostics)
}

/// The FHIR `issue.code` (`IssueType`) for an HTTP status.
fn issue_type(status: StatusCode) -> IssueType {
    match status {
        StatusCode::NOT_FOUND => IssueType::NotFound,
        StatusCode::UNPROCESSABLE_ENTITY | StatusCode::BAD_REQUEST => IssueType::Invalid,
        StatusCode::NOT_IMPLEMENTED
        | StatusCode::UNSUPPORTED_MEDIA_TYPE
        | StatusCode::NOT_ACCEPTABLE => IssueType::NotSupported,
        StatusCode::UNAUTHORIZED => IssueType::Login,
        StatusCode::FORBIDDEN => IssueType::Forbidden,
        StatusCode::SERVICE_UNAVAILABLE => IssueType::Transient,
        _ => IssueType::Exception,
    }
}
