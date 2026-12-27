// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who reads the access log, for its AQL queries and the menu of a client,
//! and the query parameters, the page and the record of the administrator's
//! review (#5130).
//!
//! The review follows the ITS-REST 1.1.0 conventions the draft's ITS-REST
//! page names: `offset` and `fetch` as the Query API's
//! (`docs/specs/openehr/ITS-REST/specifications/parameters/query/offset.yaml`,
//! `fetch.yaml`) and ISO 8601 date-times. A parameter the review does not
//! offer, or a value outside its form, is a `400`. The log serves the person's
//! right to the information on each access (EHDS Art 9(1) and (2),
//! `docs/law/eu/ehds/text.html`) and its review (Annex II 3.3); the parameters
//! and the paging are our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a page of the access log is a JSON document of ITS-JSON records, which no \
              generated type carries"
)]

use std::sync::Arc;

use axum::response::{IntoResponse, Response};
use http::{HeaderMap, StatusCode};
use openehr_its::rest::runtime::ApiError;
use serde_json::{Value, json};

use ferroehr::access_log::search::{LOG_QUERY, LogQuery};
use ferroehr::access_log::view::{LogStanding, OwnLog};
use ferroehr::system_log::event::{EntryScope, QueryNaming};
use fhir_search::token::Token;
use openehr_rm::draft::access_control::terminology::log::Authorisation;
use openehr_rm::draft::access_control::terminology::{CallerKind, Term};
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

use crate::extensions::access::authn::{Principal, current_principal};
use crate::extensions::access::authz::AuthzHandle;
use crate::extensions::access::authz::classify::OperationClass;
use crate::overview::error::RestError;
use crate::overview::params::query_pairs;
use crate::state::AppState;
use crate::system_log::middleware::AuditObject;

/// The parameters of the review of the whole log (the draft's ITS-REST page).
const REVIEW_PARAMETERS: &[&str] = &[
    "ehr_id",
    "party_namespace",
    "party_type",
    "party_id",
    "issuer",
    "subject",
    "request_id",
    "from",
    "to",
    "outcome",
    "justification",
    "offset",
    "fetch",
];

/// The operation the log is read with: every query operation asks for the
/// same grant, the search of AQL data.
const LOG_READ: &str = "query_execute_adhoc_query";

/// What the current caller may read of the access log, whichever resource
/// names it: the subject of care and a representative read the subject view
/// of the EHR the evaluator's caller is confined to (the EHR of the patient
/// token's launch context, or of the subject the representation names,
/// #5446, #5532, #5614) and the entries that name their `PERSON`, any other
/// caller the admin class admits reads the full view, and any other caller is refused.
pub(crate) fn standing(state: &AppState) -> LogStanding {
    // NOTE: our own design, a server with authentication off is open, as the admin review is.
    let Some(principal) = current_principal() else {
        return LogStanding::Reviewer;
    };
    let caller = crate::extensions::access::caller::current_caller(state);
    if matches!(
        caller.kind,
        CallerKind::Subject | CallerKind::Representative
    ) {
        let person = own_person(caller.kind, &principal);
        return if caller.own_ehrs.is_empty() && person.is_none() {
            LogStanding::Refused
        } else {
            LogStanding::Person(Arc::new(OwnLog {
                ehrs: caller.own_ehrs,
                person,
                launch_only: crate::extensions::access::caller::patient_grants_only(
                    Some(&principal),
                    LOG_READ,
                ),
            }))
        };
    }
    let authz = state.authz();
    let admitted = authz
        .as_deref()
        .and_then(AuthzHandle::rbac)
        .is_none_or(|rbac| rbac.admits(OperationClass::Admin, &principal.roles));
    if admitted {
        LogStanding::Reviewer
    } else {
        LogStanding::Refused
    }
}

/// The `PERSON` the log of a caller of `kind` is about: the one the login
/// binding bound a subject of care to as themself, or the one a
/// representative's stored representation names; `None` when neither names one
/// this CDR stores.
fn own_person(kind: CallerKind, principal: &Principal) -> Option<uuid::Uuid> {
    match kind {
        // NOTE: BASE `PARTY_REF.id`, a login may be bound to a party another repository keeps
        // under an id of its own form, which legitimately names no container here.
        CallerKind::Subject => principal.own.as_ref()?.id().parse().ok(),
        CallerKind::Representative => principal
            .represented
            .as_ref()?
            .portal
            .as_ref()
            .map(|portal| portal.subject),
        _ => None,
    }
}

/// The largest page served: our own design.
const MAX_FETCH: i64 = 1000;

/// The filter the query string `query` names, each parameter one of
/// [`REVIEW_PARAMETERS`].
///
/// # Errors
/// A `400` naming the first parameter the review does not offer, repeated, or
/// outside its form.
pub(crate) fn log_query(query: Option<&str>) -> Result<LogQuery, RestError> {
    let mut filter = LogQuery::default();
    let mut seen: Vec<String> = Vec::new();
    for (name, value) in query.map_or_default(query_pairs) {
        if !REVIEW_PARAMETERS.contains(&name.as_str()) {
            return Err(malformed(format!(
                "the access log takes no `{name}` parameter here"
            )));
        }
        if seen.contains(&name) {
            return Err(malformed(format!("`{name}` is given more than once")));
        }
        set(&mut filter, &name, value)?;
        seen.push(name);
    }
    Ok(filter)
}

/// Set the member `name` of `filter` to `value`.
fn set(filter: &mut LogQuery, name: &str, value: String) -> Result<(), RestError> {
    match name {
        "from" => filter.from = Some(instant(name, &value)?),
        "to" => filter.to = Some(instant(name, &value)?),
        "justification" => filter.justification = Some(justification(name, &value)?),
        "offset" => filter.offset = count(name, &value, 0, i64::MAX)?,
        "fetch" => filter.fetch = count(name, &value, 1, MAX_FETCH)?,
        "ehr_id" => {
            crate::overview::version_id::parse_ehr_id(&value)?;
            filter.ehr_id = Some(value);
        }
        "outcome" => filter.outcome = Some(term(name, &value)?),
        "party_namespace" => filter.party.namespace = Some(value),
        "party_type" => filter.party.class = Some(value),
        "party_id" => filter.party.id = Some(value),
        "issuer" => filter.issuer = Some(value),
        "subject" => filter.subject = Some(value),
        "request_id" => filter.request_id = Some(value),
        other => {
            return Err(malformed(format!(
                "the access log takes no `{other}` parameter"
            )));
        }
    }
    Ok(())
}

/// `value`, an ISO 8601 date-time with its offset, as an instant.
fn instant(name: &str, value: &str) -> Result<jiff::Timestamp, RestError> {
    value.parse().map_err(|_unparsed: jiff::Error| {
        malformed(format!(
            "`{name}` is an ISO 8601 date-time with an offset, such as 2026-11-13T09:00:00Z"
        ))
    })
}

/// `value`, a token `terminology_id|code` (FHIR R4 search.html §3.1.1.4.10),
/// as the term of `T`'s group it names.
///
/// The term is recognised by its coded content, never its rubric, and a bare
/// code assumes no terminology: our own design, after the token of the FHIR
/// `AuditEvent` `action` and `outcome` search parameters.
fn term<T: Term>(name: &str, value: &str) -> Result<T, RestError> {
    match Token::parse(value) {
        Ok(Token::SystemCode { system, code }) => {
            T::read(&system, &code).map_err(|outside| malformed(format!("`{name}`: {outside}")))
        }
        Ok(_) | Err(_) => Err(malformed(format!(
            "`{name}` is a token terminology_id|code naming a term of the {} group",
            T::GROUP.rubric()
        ))),
    }
}

/// `value`, `justification` or `emergency`, as the `access authorisation`
/// term of a justified access.
fn justification(name: &str, value: &str) -> Result<Authorisation, RestError> {
    match value {
        "justification" => Ok(Authorisation::Justification),
        "emergency" => Ok(Authorisation::Emergency),
        _ => Err(malformed(format!(
            "`{name}` is `justification` or `emergency`"
        ))),
    }
}

/// `value`, an integer from `least` to `most`.
fn count(name: &str, value: &str, least: i64, most: i64) -> Result<i64, RestError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|number| (least..=most).contains(number))
        .ok_or_else(|| malformed(format!("`{name}` is an integer from {least} to {most}")))
}

/// The `400` naming a malformed filter.
fn malformed(message: String) -> RestError {
    RestError::from(ApiError::BadRequest(message))
}

/// The page of `records`, answered under `filter`'s paging.
///
/// # Errors
/// A `500` when a record has no JSON form.
pub(crate) fn page(records: &[AccessLogRecord], filter: &LogQuery) -> Result<Value, RestError> {
    let entries = serde_json::to_value(records).map_err(|error| {
        RestError::from(crate::overview::error::internal_fault_caused(
            "render the access-log records",
            &error,
        ))
    })?;
    Ok(json!({ "offset": filter.offset, "fetch": filter.fetch, "entries": entries }))
}

/// The answer to a review of the log, `answered` with the records it served,
/// carrying the record of the read whatever it answers.
///
/// That record writes its own access-log entry (the draft's recording rule 4;
/// DICOM PS3.15 A.5.3.2 "Audit Log Used"), naming the records served and
/// the filter by its digest.
pub(crate) fn recorded(
    headers: &HeaderMap,
    answered: Result<(Value, Option<usize>), RestError>,
    query: Option<&str>,
) -> Response {
    let (mut resp, served) = match answered {
        Ok((body, served)) => (
            crate::negotiate::body::respond(headers, StatusCode::OK, &body),
            served,
        ),
        Err(error) => (error.into_response(), None),
    };
    resp.extensions_mut().insert(AuditObject {
        result_count: served.and_then(|served| u64::try_from(served).ok()),
        query: query.map(|text| QueryNaming::of(LOG_QUERY, text, None)),
        entry: EntryScope::LogRead,
        ..AuditObject::default()
    });
    resp
}
