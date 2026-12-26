// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The review of the access log (#5130).
//!
//! It lists the log's records across EHRs (EHDS Annex II 3.3), and each read
//! writes its own access-log entry. The log is sealed and verified by the
//! `ferroehr access-log` commands `checkpoint` and `verify`. **Our own
//! extension.**
//!
//! No openEHR ITS-REST operation governs the route: the access log is a
//! draft openEHR package FerroEHR proposes, and its ITS-REST resource is
//! part of that proposal (`docs/specifications/access-log`, the ITS-REST page).
//! One EHR's log moves to another system through the `ferroehr access-log`
//! commands `export` and `import`, run by the operators.

#![expect(
    clippy::disallowed_types,
    reason = "the counts join the JSON page of the review, which no generated type carries"
)]

use axum::response::Response;
use serde_json::json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use ferroehr::access_log::search::LogQuery;
use openehr_rm::draft::access_control::terminology::log::{Authorisation, Outcome};

use super::body::AdminRefusal;
use crate::api::access_log_query::{log_query, page, recorded};
use crate::api::{RequestParts, guarded_handler};
use crate::overview::error::RestError;
use crate::state::AppState;

/// The access-log review route as a native `utoipa-axum` router.
pub(crate) fn access_log_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(admin_list_access_log))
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

/// The `admin_list_access_log` operation.
async fn review(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let answered = async {
        let filter = log_query(parts.query.as_deref())?;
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
        let mut answer = page(&records, &filter)?;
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
    Ok(recorded(&parts.headers, answered, query))
}
