// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The execution of the `query` API group — ad-hoc + stored AQL execution
//! (ITS-REST 1.1.0 QUERY API). Every operation runs the same frame: the
//! access evaluator's condition, its ad-hoc ([`super::adhoc`]), stored
//! ([`super::stored`]) or cohort ([`super::cohort`]) execution path, and
//! renders the assembled `RESULT_SET` (with its spec-mandated `ETag`) via
//! [`super::response`].
//!
//! Spec: the six released operations, their parameter lists, and their
//! `RESULT_SET` response are `query-codegen.openapi.yaml` +
//! `docs/query/{Request,Response}.md`. The seventh, `query_execute_cohort`
//! ([`super::cohort`]), is our own extension — no openEHR spec governs it.
//! The request-normalization + response-rendering shared by both paths lives in
//! [`super::response`].

use axum::response::{IntoResponse, Response};
use http::StatusCode;

use crate::api::RequestParts;
use crate::extensions::access::authn::attested;
use crate::overview::error::RestError;

use super::response::{self, QueryScope};
use super::{adhoc, cohort, stored};
use crate::overview::negotiate;
use crate::overview::params::query_param;
use crate::state::AppState;
use ferroehr::system_log::event::EntryScope;
use ferroehr::telemetry::stage::Stage;
use openehr_its::rest::runtime::ApiError;

/// The execution path of one query operation.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Execution {
    /// `query_execute_adhoc_query`.
    Adhoc,
    /// `query_execute_adhoc_query_body`.
    AdhocBody,
    /// `query_execute_stored_query`.
    Stored,
    /// `query_execute_stored_query_body`.
    StoredBody,
    /// `query_execute_stored_query_version`.
    StoredVersion,
    /// `query_execute_stored_query_version_body`.
    StoredVersionBody,
    /// `query_execute_cohort`, our own extension.
    Cohort,
}

/// Run one query operation along `execution`: the access scope first,
/// then the execution and the rendered `RESULT_SET`.
///
/// # Errors
/// The refusals of the execution path and of the result-set rendering.
pub(crate) async fn serve(
    state: AppState,
    parts: RequestParts,
    execution: Execution,
) -> Result<Response, RestError> {
    let scope = QueryScope {
        log_standing: crate::api::access_log_query::standing(&state),
        log_alone: crate::extensions::access::ehr_access::log_alone(&parts),
        composition_reads: crate::extensions::access::pep::composition_reads(),
    };

    let answered = match execution {
        Execution::Adhoc => adhoc::get(&state, &parts, &scope).await,
        Execution::AdhocBody => adhoc::post(&state, &parts, &scope).await,
        Execution::Stored => stored::get(&state, &parts, &scope).await,
        Execution::StoredBody => stored::post(&state, &parts, &scope).await,
        Execution::StoredVersion => stored::version_get(&state, &parts, &scope).await,
        Execution::StoredVersionBody => stored::version_post(&state, &parts, &scope).await,
        // The cohort extension: the same access condition, rendering and access
        // extensions as the released operations, over a scope resolved across
        // the pseudonymisation boundary rather than supplied.
        Execution::Cohort => {
            let outcome = cohort::execute(&state, &parts, &scope).await?;
            let suppressed = outcome.suppressed;
            let mut query = outcome.query;
            if suppressed {
                // A suppressed response discloses no EHR, so the access record
                // must name none: the served-EHR extension is what the ATNA
                // layer writes one access per served record from.
                query.served_ehrs.clear();
            }
            Ok(query)
        }
    };
    let outcome = match answered {
        Ok(outcome) => outcome,
        // NOTE: our own design, the evaluator records its own refusal, the scopes refuse a query
        // of EHR data, which is no read of the log, and any other 403 is one of the log itself.
        Err(refused)
            if refused.status() == StatusCode::FORBIDDEN && !refused.is_the_evaluators() =>
        {
            let entry = if refused.is_the_scopes() {
                EntryScope::ByDomain
            } else {
                EntryScope::LogRead
            };
            return Ok(refused_naming_its_ehr(&parts, refused, entry));
        }
        Err(error) => return Err(error),
    };
    // NOTE: our own design (#8857), an empty answer, a count of 0 or a constant would read as a
    // record that holds nothing, while the caller held none by the number they state.
    let says_nothing = outcome.may_hide_a_record() && outcome.log_read.is_none();
    if says_nothing && let Some(why) = attested::no_record() {
        let refused = RestError::from(ApiError::Forbidden(why.said().to_owned()));
        return Ok(refused_naming_its_ehr(
            &parts,
            refused,
            EntryScope::ByDomain,
        ));
    }

    let mut resp = {
        let _stage = negotiate::off_the_pool(Stage::Encode);
        response::respond_result_set(&parts.headers, &outcome.result_set)
    };
    if resp.status().is_success()
        && let Some(notices) = &outcome.notices
    {
        negotiate::notices::set_record_notices(&mut resp, **notices);
    }
    if let Some(log_read) = &outcome.log_read {
        // A query over the access log is a read of the log, and its record writes its
        // own access-log entry (the draft's recording rule 4), naming the EHR whose log
        // was read when there is one.
        resp.extensions_mut()
            .insert(crate::system_log::middleware::AuditObject {
                ehr_id: log_read.ehr_id.clone(),
                result_count: Some(outcome.served_rows),
                query: outcome.statement.clone(),
                entry: EntryScope::LogRead,
                ..crate::system_log::middleware::AuditObject::default()
            });
        return Ok(resp);
    }
    // A query rooted at a demographic class reads the party domain, and its
    // record is filed there with no clinical category, as a Demographic API
    // read is (no openEHR spec governs access logging: our own design).
    let demographic = outcome.domain == ferroehr::aql::ir::QueryDomain::Demographic;
    // The access log records one access per EHR the statement served, plus the
    // statement's own operation record. Both ride the response extensions the
    // ATNA middleware reads, so the caller identity stays in one place.
    resp.extensions_mut()
        .insert(crate::system_log::middleware::AuditObject {
            ehr_id: None,
            uid: None,
            result_count: Some(outcome.served_rows),
            domain: demographic.then_some(ferroehr::system_log::event::AccessDomain::Demographic),
            origins: outcome.served_origins.clone(),
            origin_count: (!outcome.served_origins.is_empty()).then_some(outcome.origin_count),
            content: if demographic {
                None
            } else {
                outcome.accessed.clone()
            },
            query: outcome.statement.clone(),
            ..crate::system_log::middleware::AuditObject::default()
        });
    crate::system_log::served::AuditServedParties::add(&mut resp, outcome.served_parties);
    if outcome.served_unnamed {
        if demographic {
            crate::system_log::served::AuditServedParties::leave_unnamed(&mut resp);
        } else {
            crate::system_log::served::AuditServedEhrs::leave_unnamed(&mut resp);
        }
    }
    crate::system_log::served::AuditServedEhrs::add(
        &mut resp,
        outcome.served_ehrs,
        outcome.served_ehr_content,
        outcome.statement,
    );
    Ok(resp)
}

/// The answer to a query that `refused` its caller with a `403`, its record, of
/// the kind `entry`, naming the EHR the request scoped, so the subject of care
/// reads of the attempt in their log.
fn refused_naming_its_ehr(parts: &RequestParts, refused: RestError, entry: EntryScope) -> Response {
    // NOTE: our own design, a scope that does not read was refused `400` before the query ran.
    let scoped = query_param(parts.query.as_deref(), "ehr_id")
        .map_err(RestError::from)
        .and_then(|named| response::ehr_scope(named, &parts.headers))
        .unwrap_or_default();
    let mut resp = refused.into_response();
    resp.extensions_mut()
        .insert(crate::system_log::middleware::AuditObject {
            ehr_id: scoped.first().map(ToString::to_string),
            entry,
            ..crate::system_log::middleware::AuditObject::default()
        });
    resp
}
