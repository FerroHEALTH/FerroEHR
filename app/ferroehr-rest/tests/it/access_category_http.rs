// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a category of data covers (#8158), over the assembled router: the
//! category map in force at `GET {extensions}/access/categories`, and how many
//! compositions of a record a directive's data scopes cover at
//! `POST {extensions}/ehr/{ehr_id}/ehr_access/coverage`.
//!
//! A person restricts the access of professionals to "all or parts" of their
//! data (Regulation (EU) 2025/327, EHDS, Art. 8, `docs/law/eu/ehds/text.html`).
//! The cases hold the count to what the access evaluator then refuses, over the
//! shipped map and over a deployment's own, and hold that no one but a reader of
//! the settings is told it. No openEHR spec governs either route: our own design.

use axum::Router;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_restriction_http::{app_mapped, commit, ehr, send};
use crate::common;
use crate::common::{BASE, EXT};

/// The code system of the priority categories of EHDS Art. 14(1).
const PRIORITY: &str = ehds_logging::category::PRIORITY_SYSTEM;
/// The category the shipped map puts the fixture's template in.
const SUMMARIES: &str = "Patient-Summaries";
/// A category the shipped map puts nothing of the fixture in.
const REPORTS: &str = "Laboratory-Reports";
/// An EHR id no EHR holds.
const UNKNOWN_EHR: &str = "66666666-7777-4888-9999-000000000000";

/// The app of the restriction cases, whose service knows the administrator's role,
/// as a server does: the settings are the administrator's to read.
async fn app() -> (testkit::TestDb, PgPool, Router) {
    let mapping = crate::party_binding_http::mapping().with_admin_role("ADMIN");
    app_mapped(mapping).await
}

/// An `ACCESS_DATA_SCOPE` naming the priority category `code`.
fn category(code: &str) -> Value {
    json!({ "categories": [{ "_type": "DV_CODED_TEXT", "value": code,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": PRIORITY },
            "code_string": code } }] })
}

/// What `user` is answered on the coverage of `scopes` in `ehr`.
async fn coverage(app: &Router, ehr: &str, user: &str, scopes: &Value) -> (StatusCode, Value) {
    let (status, body) = send(
        app,
        "POST",
        &format!("{EXT}/ehr/{ehr}/ehr_access/coverage"),
        user,
        None,
        Some(("application/json", json!({ "scopes": scopes }).to_string())),
    )
    .await;
    (status, serde_json::from_str(&body).expect("a JSON body"))
}

/// The category map in force, as `user` reads it.
async fn categories(app: &Router, user: &str) -> Value {
    let uri = format!("{EXT}/access/categories");
    let (status, body) = send(app, "GET", &uri, user, None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).expect("a JSON body")
}

/// The entry of the priority category `code` in `map`.
fn entry<'a>(map: &'a Value, code: &str) -> &'a Value {
    map["categories"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["system"] == PRIORITY && entry["code"] == code)
        })
        .expect("every priority category is listed")
}

/// How many compositions of `ehr` a query serves the clinician.
async fn served(app: &Router, ehr: &str) -> usize {
    let q = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    let uri = format!("{BASE}/query/aql?q={q}&ehr_id={ehr}");
    let (status, body) = send(app, "GET", &uri, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).expect("a RESULT_SET")["rows"]
        .as_array()
        .map_or(0, Vec::len)
}

/// Writes, as the controller, a restriction on each of `codes` to `ehr`, one
/// directive each, and returns the headers of the answer.
async fn restrict(app: &Router, ehr: &str, codes: &[&str]) -> HeaderMap {
    let uri = format!("{EXT}/ehr/{ehr}/ehr_access");
    let root = common::basic_credential("root");
    let read = common::req("GET", &uri)
        .auth(&root)
        .accept("application/json");
    let (status, _, body) = common::send(app, read.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut access: Value = serde_json::from_str(&body).expect("an EHR_ACCESS");
    let current = access["uid"]["value"].as_str().expect("a uid").to_owned();
    if let Some(members) = access.as_object_mut() {
        members.remove("uid");
    }
    let directives: Vec<Value> = codes
        .iter()
        .map(|code| {
            let mut directive = common::access_directive("restriction", &[]);
            directive["data"] = json!([category(code)]);
            directive
        })
        .collect();
    access["settings"] = common::directive_settings(&directives);
    let write = common::req("PUT", &uri)
        .auth(&root)
        .if_match(format!("\"{current}\""))
        .json(access.to_string());
    let (status, headers, body) = common::send(app, write.build()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    headers
}

/// Puts the root archetype of the fixture's compositions in `code`, by a map
/// of the deployment's own.
async fn declare(app: &Router, code: &str) {
    let write = common::req("PUT", format!("{EXT}/admin/registers/audit-categories"))
        .auth(common::basic_credential("root"))
        .if_match("\"0\"")
        .json(
            json!({ "archetypes": { "openEHR-EHR-COMPOSITION.health_summary.v1": [code] } })
                .to_string(),
        );
    let (status, body) = common::send_body(app, write.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Over the shipped map: a scope is counted alone and together with the others,
/// a restriction on the category then refuses exactly the counted compositions,
/// and the write names the directive that covers nothing.
#[tokio::test]
async fn the_count_is_what_a_restriction_then_refuses() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    commit(&app, &ehr).await;
    assert_eq!(served(&app, &ehr).await, 2);

    let asked = json!([category(SUMMARIES), category(REPORTS)]);
    let (status, counted) = coverage(&app, &ehr, "root", &asked).await;
    assert_eq!(status, StatusCode::OK, "{counted}");
    let covered = json!({ "compositions": 2, "each": [2, 0], "together": 2 });
    assert_eq!(counted, covered);
    let (_, whole) = coverage(&app, &ehr, "root", &json!([])).await;
    assert_eq!(
        whole,
        json!({ "compositions": 2, "each": [], "together": 2 }),
        "no scope is the whole record"
    );

    let headers = restrict(&app, &ehr, &[REPORTS]).await;
    assert_eq!(
        headers.get("covers-nothing").and_then(|v| v.to_str().ok()),
        Some("directives[0]"),
        "the write says that it hides nothing"
    );
    assert_eq!(served(&app, &ehr).await, 2, "and it hides nothing");

    let headers = restrict(&app, &ehr, &[SUMMARIES]).await;
    assert!(headers.get("covers-nothing").is_none(), "{headers:?}");
    assert_eq!(served(&app, &ehr).await, 0, "the counted compositions");
    let (_, counted) = coverage(&app, &ehr, "root", &asked).await;
    assert_eq!(counted, covered, "the controller reads the same count");
}

/// Over a map of the deployment's own, which replaces the shipped one whole:
/// the count, the listing and the refusal follow it, by the root archetype of
/// a template the map does not name.
#[tokio::test]
async fn the_count_follows_the_deployments_own_map() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    let shipped = categories(&app, "clinician").await;
    assert_eq!(shipped["source"], json!("shipped"), "{shipped}");
    let stored = entry(&shipped, SUMMARIES)["stored_templates"].clone();
    assert_eq!(stored.as_array().map(Vec::len), Some(1), "{shipped}");
    assert_eq!(entry(&shipped, REPORTS)["stored_templates"], json!([]));
    assert_eq!(shipped["unmapped_templates"], json!([]), "{shipped}");

    declare(&app, REPORTS).await;
    let own = categories(&app, "clinician").await;
    assert_eq!(own["source"], json!("declared"), "{own}");
    assert_eq!(entry(&own, REPORTS)["stored_templates"], stored, "{own}");
    assert_eq!(entry(&own, SUMMARIES)["stored_templates"], json!([]));

    let asked = json!([category(SUMMARIES), category(REPORTS)]);
    let (_, counted) = coverage(&app, &ehr, "root", &asked).await;
    assert_eq!(
        counted,
        json!({ "compositions": 1, "each": [0, 1], "together": 1 })
    );
    restrict(&app, &ehr, &[REPORTS]).await;
    assert_eq!(served(&app, &ehr).await, 0, "the counted composition");
}

/// A professional is answered on the coverage of a record as on one no EHR
/// holds, before and after a restriction, so nothing tells them of one.
#[tokio::test]
async fn a_professional_is_told_nothing_of_a_records_coverage() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    let asked = json!([category(SUMMARIES)]);
    let answer = async |id: &str| {
        let (status, mut body) = coverage(&app, id, "clinician", &asked).await;
        if let Some(members) = body.as_object_mut() {
            members.remove("instance");
        }
        (status, body.to_string().replace(id, "the-ehr"))
    };
    let unknown = answer(UNKNOWN_EHR).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND, "{unknown:?}");
    assert_eq!(answer(&ehr).await, unknown);
    restrict(&app, &ehr, &[SUMMARIES]).await;
    assert_eq!(answer(&ehr).await, unknown);
}

/// A scope is held to the rules of the settings write: one that names nothing
/// breaks them, and a body of another shape does not read.
#[tokio::test]
async fn a_scope_the_write_refuses_is_refused() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let (status, body) = coverage(&app, &ehr, "root", &json!([{}])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let unread = json!([{ "category": "Laboratory-Reports" }]);
    let (status, body) = coverage(&app, &ehr, "root", &unread).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let request = common::req("POST", format!("{EXT}/ehr/{ehr}/ehr_access/coverage"))
        .auth(common::basic_credential("root"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({ "data": [] }).to_string());
    let (status, body) = common::send_body(&app, request.build()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
