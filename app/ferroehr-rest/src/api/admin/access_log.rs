// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN operations on the access log: its review (#5130) and its
//! integrity (#5129).
//!
//! They list the log's records across EHRs for review (EHDS Annex II 3.3),
//! answer a stored checkpoint, seal the committed entries on demand and
//! verify the log. Each read of the records writes its own access-log entry.
//! **Our own extension.**
//!
//! No openEHR ITS-REST operation governs these routes: the access log is a
//! draft openEHR package FerroEHR proposes, and its ITS-REST resources are
//! part of that proposal (`docs/specifications/access-log`, the ITS-REST page).
//! One EHR's log moves to another system through the `ferroehr access-log`
//! commands `export` and `import`, run by the operators.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 8): the verification report \
              is an operational document, not an RM resource"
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
use ferroehr::access_log::view::{LogReader, Restrictions};
use ferroehr::versioning::signature::signer::AttestError;
use openehr_rm::draft::access_control::terminology::log::{Authorisation, Outcome};

use super::body::AdminRefusal;
use crate::api::access_log_query::{REVIEW_PARAMETERS, log_query, page, recorded};
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;

/// The access-log integrity routes as a native `utoipa-axum` router.
pub(crate) fn access_log_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(admin_list_access_log))
        .routes(routes!(
            admin_get_access_log_checkpoint,
            admin_seal_access_log_checkpoint
        ))
        .routes(routes!(admin_verify_access_log))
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

/// The wired access log, or the refusal of a server that wired none.
fn wired(state: &AppState) -> Result<Checkpoints, RestError> {
    state.backend().access_log().cloned().ok_or_else(|| {
        RestError::from(ApiError::ServiceUnavailable(
            "the access log is not wired on this server".to_owned(),
        ))
    })
}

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
