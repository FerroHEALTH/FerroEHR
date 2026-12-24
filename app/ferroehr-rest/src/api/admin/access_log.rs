// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN operations on the access log: its review (#5130) and its
//! integrity (#5129).
//!
//! They list the log's records across EHRs for review (EHDS Annex II 3.3),
//! answer the seals of the windows over a span of its entry ids and a stored
//! checkpoint, seal the committed entries on demand, verify the log, and
//! export one EHR's log as a signed bundle for its transfer to another
//! system (#6242). Each read of the records or the seals writes its own
//! access-log entry. **Our own extension.**
//!
//! No openEHR ITS-REST operation governs these routes: the access log is a
//! draft openEHR package FerroEHR proposes, and its ITS-REST resources are
//! part of that proposal (`docs/specifications/access-log`, the ITS-REST page).
//! The import of an exported log is the `ferroehr access-log import`
//! command, run by the operator of the receiving system.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 8): the verification report and the \
              export are operational documents, not RM resources"
)]

use axum::response::Response;
use http::StatusCode;
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use openehr_its::rest::runtime::ApiError;

use ferroehr::access_log::checkpoint::{Checkpoints, Verification};
use ferroehr::access_log::search::LogQuery;
use ferroehr::access_log::store::AccessLogError;
use ferroehr::access_log::transfer::TransferError;
use ferroehr::access_log::view::{LogReader, Restrictions};
use ferroehr::versioning::signature::signer::AttestError;
use openehr_rm::draft::access_control::terminology::log::{Authorisation, Outcome};

use super::body::{AdminRefusal, required_query};
use crate::api::access_log_query::{REVIEW_PARAMETERS, log_query, page, recorded};
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;

/// The access-log integrity routes as a native `utoipa-axum` router.
pub(crate) fn access_log_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(admin_list_access_log))
        .routes(routes!(admin_access_log_seals))
        .routes(routes!(
            admin_get_access_log_checkpoint,
            admin_seal_access_log_checkpoint
        ))
        .routes(routes!(admin_verify_access_log))
        .routes(routes!(admin_export_access_log))
}

guarded_handler! {
    /// The records of the access log across EHRs, newest first, for review
    /// (`GET /admin/access-log`). **Our own extension.**
    #[utoipa::path(
        get, path = "/admin/access-log", tag = "admin-access-log",
        params(
            ("ehr_id" = Option<String>, Query, description = "The EHR the entries are about."),
            ("party_namespace" = Option<String>, Query,
             description = "The `PARTY_REF.namespace` of the accessing party."),
            ("party_type" = Option<String>, Query,
             description = "The `PARTY_REF.type` of the accessing party."),
            ("party_id" = Option<String>, Query,
             description = "The `PARTY_REF.id` of the accessing party."),
            ("issuer" = Option<String>, Query,
             description = "The issuer of the accessor's credential."),
            ("subject" = Option<String>, Query,
             description = "The subject of the accessor's credential."),
            ("request_id" = Option<String>, Query,
             description = "The request the entries were written in."),
            ("from" = Option<String>, Query,
             description = "The first `time_recorded` selected, an ISO 8601 date-time."),
            ("to" = Option<String>, Query,
             description = "The last `time_recorded` selected, an ISO 8601 date-time."),
            ("outcome" = Option<String>, Query,
             description = "A term of the `access outcome` group by its coded content, the token \
                            `terminology_id|code`, such as `openehr_access|refused`."),
            ("justification" = Option<String>, Query,
             description = "`justification` or `emergency`: only the entries an access \
                            justification of that kind admitted, with the reason the \
                            accessor stated."),
            ("offset" = Option<i64>, Query, description = "Records skipped; default 0."),
            ("fetch" = Option<i64>, Query,
             description = "The most records answered, 1 to 1000; default 100.")
        ),
        responses(
            (status = 200, description = "`offset`, `fetch` and `entries`, each record, entry \
                                          or tombstone, in its ITS-JSON form with its link; \
                                          `total`, the records the filter selects, and \
                                          `counts`, those of them an emergency admitted \
                                          (`emergency`) and those refused (`refused`).",
             body = serde_json::Value),
            (status = 400, description = "A parameter the route does not take, or a value \
                                          outside its form.", body = serde_json::Value),
            (status = 409, description = "The local audit store, which holds the access \
                                          log, is off.", body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_list_access_log
        => |state, parts| super::body::gated(state, parts, review)
}

guarded_handler! {
    /// The seals of the windows that cover a span of the access log's entry
    /// ids (`GET /admin/access-log/seals`). **Our own extension.**
    #[utoipa::path(
        get, path = "/admin/access-log/seals", tag = "admin-access-log",
        params(
            ("from_id" = i64, Query, description = "The first entry id of the span."),
            ("to_id" = i64, Query,
             description = "The last entry id of the span, less than 10000 after the first."),
        ),
        responses(
            (status = 200, description = "`seals`: each window that covers an entry id of the \
                                          span, in window order, with its `window_no`, \
                                          `first_id`, `last_id`, `entries`, \
                                          `previous_digest`, `digest` and whether it was \
                                          `folded`.",
             body = serde_json::Value),
            (status = 400, description = "A bound is missing or outside its form, or the \
                                          span is 10000 or longer.",
             body = serde_json::Value),
            (status = 409, description = "The local audit store, which holds the access \
                                          log, is off.", body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_access_log_seals
        => |state, parts| super::body::gated(state, parts, seals)
}

guarded_handler! {
    /// The newest stored checkpoint of the access log, or the one at
    /// `sequence` (`GET /admin/access-log/checkpoint`). **Our own extension.**
    #[utoipa::path(
        get, path = "/admin/access-log/checkpoint", tag = "admin-access-log",
        params(
            ("sequence" = Option<i64>, Query,
             description = "The sequence of the checkpoint; the newest when absent."),
        ),
        responses(
            (status = 200, description = "The checkpoint, as its ITS-JSON \
                                          `ACCESS_LOG_CHECKPOINT`.",
             body = serde_json::Value),
            (status = 400, description = "`sequence` is not an integer.",
             body = serde_json::Value),
            (status = 404, description = "No checkpoint is stored, or none at `sequence`.",
             body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_get_access_log_checkpoint
        => |state, parts| super::body::gated(state, parts, checkpoint)
}

guarded_handler! {
    /// The checkpoint of the head of the access log, sealed when no append
    /// sealed it (`POST /admin/access-log/checkpoint`). **Our own
    /// extension.**
    #[utoipa::path(
        post, path = "/admin/access-log/checkpoint", tag = "admin-access-log",
        responses(
            (status = 200, description = "The checkpoint of the head of the chain, as its \
                                          ITS-JSON `ACCESS_LOG_CHECKPOINT`. The chainer seals \
                                          the head it rests on while the keyring holds a key, \
                                          so a head already sealed answers its stored checkpoint.",
             body = serde_json::Value),
            (status = 404, description = "The chain is empty.", body = serde_json::Value),
            (status = 409, description = "The keyring holds no OpenPGP key to sign with.",
             body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_seal_access_log_checkpoint
        => |state, parts| super::body::gated(state, parts, seal)
}

guarded_handler! {
    /// Verify the access log against its newest checkpoint
    /// (`POST /admin/access-log/verify`). **Our own extension.**
    ///
    /// The whole chain is recomputed, tombstones taken as recorded; the
    /// checkpoint's proof and the link it seals are checked, and every log
    /// imported from another system is verified against each of its
    /// checkpoints. A finding is not a request failure.
    #[utoipa::path(
        post, path = "/admin/access-log/verify", tag = "admin-access-log",
        responses(
            (status = 200, description = "The verification ran. `intact` is true when a \
                                          checkpoint was there to verify against and nothing \
                                          failed; `findings` names each failure of the \
                                          checkpoint, `chain` each \
                                          damaged record or boundary of the chain, \
                                          `imported` each failure of a log imported from \
                                          another system against one of its checkpoints.",
             body = serde_json::Value, example = json!({
                 "intact": false,
                 "checkpoint": { "sequence": 48213, "digest": "<64 hex>" },
                 "findings": ["the checkpoint at 48213 is not signed by a trusted key"],
                 "chain": [{ "chain_seq": 48190,
                             "finding": "record content was modified after it was written" }],
                 "imported": [{ "system_id": "cdr-a.example.org", "checkpoint": 912,
                                "finding": "the link at 905 does not link to the link before it" }]
             })),
            AdminRefusal
        )
    )]
    admin_verify_access_log
        => |state, parts| super::body::gated(state, parts, verify)
}

guarded_handler! {
    /// Export one EHR's access log for its transfer to another system
    /// (`GET /admin/access-log/export?ehr_id=`). **Our own extension.**
    #[utoipa::path(
        get, path = "/admin/access-log/export", tag = "admin-access-log",
        params(
            ("ehr_id" = String, Query, description = "The EHR whose log is exported."),
        ),
        responses(
            (status = 200, description = "The EHR's records with their links, every link \
                                          and gap of folded tombstones from the first of \
                                          them to the checkpoint they verify against, and \
                                          that checkpoint, verified before it is answered. `ferroehr access-log import` \
                                          reads this document.",
             body = serde_json::Value),
            (status = 400, description = "`ehr_id` is missing.", body = serde_json::Value),
            (status = 404, description = "The log holds no record of the EHR.",
             body = serde_json::Value),
            (status = 409, description = "No checkpoint covers the records and the keyring \
                                          holds no OpenPGP key to seal one.",
             body = serde_json::Value),
            AdminRefusal
        )
    )]
    admin_export_access_log
        => |state, parts| super::body::gated(state, parts, export)
}

/// The wired access log, or the refusal of a server that wired none.
fn wired(state: &AppState) -> Result<Checkpoints, RestError> {
    state.backend().access_log().cloned().ok_or_else(|| {
        RestError::from(ApiError::ServiceUnavailable(
            "the access log is not wired on this server".to_owned(),
        ))
    })
}

/// The longest span of entry ids one read answers: our own design.
const MAX_SPAN: i64 = 10_000;

/// The `admin_list_access_log` operation.
async fn review(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let answered = async {
        let filter = log_query(parts.query.as_deref(), REVIEW_PARAMETERS)?;
        let backend = state.backend();
        let emergency = LogQuery {
            justification: Some(Authorisation::Emergency),
            ..filter.clone()
        };
        let refused = LogQuery {
            outcome: Some(Outcome::Refused),
            ..filter.clone()
        };
        // NOTE: our own design (#5879), a request holds one connection of a pool at a time, so
        // the four reads run in turn.
        let records = backend.access_log_search(&filter).await?;
        let total = backend.access_log_count(&filter).await?;
        let emergency = backend.access_log_count(&emergency).await?;
        let refused = backend.access_log_count(&refused).await?;
        let mut answer = page(
            &records,
            &filter,
            LogReader::Reviewer,
            &Restrictions::default(),
        )?;
        // NOTE: `page` answers an object, so the members always join it.
        if let Some(members) = answer.as_object_mut() {
            members.insert("total".to_owned(), json!(total));
            members.insert(
                "counts".to_owned(),
                json!({ "emergency": emergency, "refused": refused }),
            );
        }
        Ok((answer, Some(records.len())))
    }
    .await;
    let query = parts.query.as_deref();
    Ok(recorded(&parts.headers, answered, None, None, query))
}

/// The `admin_access_log_seals` operation.
async fn seals(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let answered = async {
        let from = sequence(&required_query(&parts, "from_id")?, "from_id")?;
        let to = sequence(&required_query(&parts, "to_id")?, "to_id")?;
        if to < from || to.checked_sub(from).is_none_or(|span| span >= MAX_SPAN) {
            return Err(RestError::from(ApiError::BadRequest(format!(
                "`to_id` is at least `from_id` and less than {MAX_SPAN} after it"
            ))));
        }
        let seals = state.backend().access_log_seals(from, to).await?;
        let served = seals.len();
        Ok((json!({ "seals": seals }), Some(served)))
    }
    .await;
    let query = parts.query.as_deref();
    Ok(recorded(&parts.headers, answered, None, None, query))
}

/// The `admin_get_access_log_checkpoint` operation.
async fn checkpoint(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let checkpoints = wired(&state)?;
    let stored = match crate::params::query_param(parts.query.as_deref(), "sequence")? {
        Some(raw) => checkpoints.at(sequence(&raw, "sequence")?).await,
        None => checkpoints.latest(None).await,
    }
    .map_err(log_error)?
    .ok_or_else(|| {
        RestError::from(ApiError::NotFound(
            "no access-log checkpoint is stored there".to_owned(),
        ))
    })?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &stored,
    ))
}

/// `raw`, the entry id `name` names.
fn sequence(raw: &str, name: &str) -> Result<i64, RestError> {
    raw.parse::<i64>()
        .ok()
        .filter(|seq| *seq >= 1)
        .ok_or_else(|| {
            RestError::from(ApiError::BadRequest(format!(
                "`{name}` is an entry id, a positive integer"
            )))
        })
}

/// The `admin_seal_access_log_checkpoint` operation.
async fn seal(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let checkpoint = wired(&state)?
        .seal()
        .await
        .map_err(log_error)?
        .ok_or_else(|| RestError::from(ApiError::NotFound("the access log is empty".to_owned())))?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &checkpoint,
    ))
}

/// The `admin_verify_access_log` operation.
async fn verify(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let verification = wired(&state)?.verify(None).await.map_err(log_error)?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &verification_report(&verification),
    ))
}

/// The `admin_export_access_log` operation.
async fn export(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let ehr_id = required_query(&parts, "ehr_id")?;
    let export = wired(&state)?
        .export(&ehr_id)
        .await
        .map_err(|error| match error {
            TransferError::Log(error) => log_error(error),
            TransferError::NoRecords { .. } => {
                RestError::from(ApiError::NotFound(error.to_string()))
            }
            other => {
                tracing::error!(error = %other, "the access-log export does not verify");
                RestError::from(ApiError::Internal(other.to_string()))
            }
        })?;
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &export,
    ))
}

/// The answer to a store or signing failure.
fn log_error(error: AccessLogError) -> RestError {
    match error {
        AccessLogError::Sign(AttestError::NoKey) => {
            RestError::from(ApiError::Conflict(AttestError::NoKey.to_string()))
        }
        other => {
            tracing::error!(error = %other, "the access-log operation failed");
            RestError::from(ApiError::Internal(
                "the access-log operation failed; see the server log".to_owned(),
            ))
        }
    }
}

/// The verification report as the response body.
fn verification_report(verification: &Verification) -> Value {
    json!({
        "intact": verification.intact(),
        "checkpoint": verification.checkpoint.as_ref().map(|checkpoint| json!({
            "sequence": checkpoint.sequence,
            "digest": checkpoint.digest,
            "time_sealed": checkpoint.time_sealed.value,
        })),
        "findings": verification
            .findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        "chain": verification
            .chain
            .iter()
            .map(|finding| json!({
                "chain_seq": finding.chain_seq,
                "finding": finding.finding,
            }))
            .collect::<Vec<_>>(),
        "imported": verification
            .imported
            .iter()
            .map(|finding| json!({
                "system_id": finding.system_id,
                "bundle": finding.bundle,
                "finding": finding.to_string(),
            }))
            .collect::<Vec<_>>(),
    })
}
