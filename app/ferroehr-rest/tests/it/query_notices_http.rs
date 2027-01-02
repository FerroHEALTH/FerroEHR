// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the answer of a query tells of the whole record its request names, in each form of
//! a query (#8896). No openEHR spec governs it: our own design.

use http::{StatusCode, header};
use serde_json::json;

use crate::common::{self, BASE};

/// What holds of the record of every case here, as the answer that opens it tells it.
const NOTICES: &str = "archived=2026-12-20T08:30:00Z, undone-merge=2026-12-21T10:15:00Z";
/// A population query, so the request alone names the record.
const AQL: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
/// The name it is stored under.
const STORED: &str = "org.openehr.test::query_notices";

/// Each form of a query that names one EHR tells all that holds of it, as `GET /ehr/{ehr_id}`
/// does: stored or not, sent by `GET` or `POST`, past its last page, and with the EHR named
/// twice.
#[tokio::test]
async fn every_form_of_a_query_tells_all_that_holds_of_its_record() {
    let (db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    sqlx::query(
        "UPDATE clinical.ehr SET archived_at = '2026-12-20T08:30:00Z', \
           undone_merges = jsonb_build_object($1::text, '2026-12-21T10:15:00Z')",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .execute(&db.pool())
    .await
    .expect("the record is archived and waits on an undone merge");
    let stored = common::req("PUT", format!("{BASE}/definition/query/{STORED}"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(AQL)
        .build();
    let (status, body) = common::send_body(&app, stored).await;
    assert_eq!(status, StatusCode::OK, "the query is stored: {body}");

    let q = urlencoding::encode(AQL);
    let adhoc = json!({ "q": AQL }).to_string();
    let paged = json!({ "offset": 0, "fetch": 10 }).to_string();
    for (uri, named, body) in [
        (format!("/ehr/{ehr}"), false, None),
        (format!("/query/aql?q={q}&ehr_id={ehr}"), false, None),
        (format!("/query/aql?q={q}&ehr_id={ehr}"), true, None),
        (format!("/query/aql?q={q}&offset=100&fetch=10"), true, None),
        (format!("/query/aql?ehr_id={ehr}"), false, Some(&adhoc)),
        (format!("/query/{STORED}?ehr_id={ehr}"), false, None),
        (format!("/query/{STORED}"), true, Some(&paged)),
    ] {
        let method = if body.is_some() { "POST" } else { "GET" };
        let mut request = common::req(method, format!("{BASE}{uri}"));
        if named {
            request = request.header("openehr-ehr-id", &ehr);
        }
        if let Some(body) = body {
            request = request.json(body.clone());
        }
        let (status, headers, body) = common::send(&app, request.build()).await;
        assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
        assert_eq!(
            headers
                .get("ferroehr-notices")
                .and_then(|value| value.to_str().ok()),
            Some(NOTICES),
            "{method} {uri}: {body}"
        );
    }
}
