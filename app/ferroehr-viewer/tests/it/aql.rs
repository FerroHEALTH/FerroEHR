// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The AQL page over a `wiremock` CDR: a check reads the text with the CDR's
//! own parser and asks the CDR nothing, a run posts the AQL and its
//! parameters to `POST /query/aql`, and a save stores a new version with
//! `PUT /definition/query/{qualified_query_name}/{version}` (ITS-REST 1.1.0
//! Query and Definition APIs).

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, body_string, header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// An invented query over every EHR's weights.
const WEIGHTS: &str = "SELECT e/ehr_id/value AS ehr, c/context/start_time/value AS time \
                       FROM EHR e CONTAINS COMPOSITION c WHERE c/context/start_time/value >= $since";

/// A run as the page posts it.
#[derive(Serialize)]
struct Run<'a> {
    aql: &'a str,
    parameters: BTreeMap<&'a str, &'a str>,
    page: u32,
}

/// A save as the dialog posts it.
#[derive(Serialize)]
struct Save<'a> {
    namespace: &'a str,
    name: &'a str,
    version: &'a str,
    aql: &'a str,
}

/// The body a windowed run sends the CDR.
#[derive(Serialize)]
struct Windowed<'a> {
    q: &'a str,
    offset: i64,
    fetch: i64,
    query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The body a run of a query with its own LIMIT sends the CDR.
#[derive(Serialize)]
struct Bare<'a> {
    q: &'a str,
}

#[tokio::test]
async fn the_editor_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/queries/aql")
        .await
        .assert_redirect_to(sign_in_to("/queries/aql"));
}

#[tokio::test]
async fn an_empty_editor_asks_the_cdr_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/aql")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Aql")
        .equals("aql", "")
        .equals("run", serde_json::Value::Null);
}

#[tokio::test]
async fn a_stored_query_opens_in_the_editor_at_its_latest_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/openehr/v1/definition/query/org.example.vitals::latest_blood_pressure",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/aql?from=org.example.vitals::latest_blood_pressure")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Aql")
        .has_count("checked.parameters", 2)
        .equals("checked.parameters.0", "ehr_id")
        .has_count("checked.diagnostics", 0);
}

#[tokio::test]
async fn a_misspelled_query_is_placed_by_the_check_without_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/queries/aql/check")
        .json(BTreeMap::from([("aql", "SELECT c\nFORM COMPOSITION c")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_json_path("diagnostics.0.fault", "unexpected")
        .assert_json_path("diagnostics.0.line", 2)
        .assert_json_path("diagnostics.0.column", 1)
        .assert_json_path("diagnostics.0.found", "FORM");
}

#[tokio::test]
async fn a_run_posts_the_aql_with_its_window_and_names_the_patients() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(Windowed {
            q: WEIGHTS,
            offset: 0,
            fetch: 26,
            query_parameters: BTreeMap::from([("since", "2026-11-01")]),
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("aql-run.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/queries/aql")
        .json(Run {
            aql: WEIGHTS,
            parameters: BTreeMap::from([("since", "2026-11-01")]),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Aql")
        .equals("run.state", "read")
        .has_count("run.value.rows", 4)
        .equals("run.value.columns.2", "weight")
        .equals("patients.state", "read")
        .has_count("patients.value", 1)
        .equals("patients.value.0.name", "Jordan Sample");
}

#[tokio::test]
async fn a_query_with_its_own_limit_is_sent_without_a_window() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let aql = "SELECT c/uid/value FROM COMPOSITION c LIMIT 10";
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_json(Bare { q: aql }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query-run.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/queries/aql")
        .json(Run {
            aql,
            parameters: BTreeMap::new(),
            page: 3,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("run.state", "read")
        .equals("run.value.page", 0)
        .equals("run.value.more", false);
}

#[tokio::test]
async fn an_invalid_query_is_not_sent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/queries/aql")
        .json(Run {
            aql: "SELECT c FROM",
            parameters: BTreeMap::new(),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("run", serde_json::Value::Null)
        .equals("checked.diagnostics.0.fault", "ended");
}

#[tokio::test]
async fn a_run_the_cdr_refuses_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/queries/aql")
        .json(Run {
            aql: WEIGHTS,
            parameters: BTreeMap::new(),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("run.state", "failed")
        .equals("run.failure.kind", "forbidden")
        .equals("patients", serde_json::Value::Null);
}

#[tokio::test]
async fn a_save_stores_the_aql_as_text_and_opens_the_query() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .and(path(
            "/ferroehr/rest/openehr/v1/definition/query/org.example.lab::weight_trend/1.0.0",
        ))
        .and(query_param("query_type", "AQL"))
        .and(header("content-type", "text/plain; charset=utf-8"))
        .and(body_string(WEIGHTS))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put("/queries/stored")
        .header("referer", "http://localhost/queries/aql")
        .json(Save {
            namespace: "org.example.lab",
            name: "weight_trend",
            version: "1.0.0",
            aql: WEIGHTS,
        })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/queries/stored/org.example.lab::weight_trend");
}

#[tokio::test]
async fn a_version_the_cdr_holds_is_refused_on_the_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(409))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put("/queries/stored")
        .header("referer", "http://localhost/queries/aql")
        .json(Save {
            namespace: "org.example.lab",
            name: "weight_trend",
            version: "1.0.0",
            aql: WEIGHTS,
        })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("version", "taken")]);
}

#[tokio::test]
async fn the_reserved_name_and_a_bad_version_are_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for (name, version, field, code) in [
        ("aql", "1.0.0", "name", "reserved"),
        ("weight trend", "1.0.0", "name", "grammar"),
        ("weight_trend", "1.0", "version", "grammar"),
    ] {
        viewer
            .app
            .put("/queries/stored")
            .header("referer", "http://localhost/queries/aql")
            .json(Save {
                namespace: "",
                name,
                version,
                aql: WEIGHTS,
            })
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[(field, code)]);
    }
}
