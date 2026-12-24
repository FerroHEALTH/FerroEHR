// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored queries over a `wiremock` CDR: the list reads every version
//! (`GET /definition/query`), a query reads its own
//! (`GET /definition/query/{qualified_query_name}`), a run posts its
//! parameters to `POST /query/{qualified_query_name}[/{version}]` (ITS-REST
//! 1.1.0 Definition and Query APIs), and a delete is the CDR's
//! `DELETE /admin/query/{qualified_query_name}/{version}`.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, header, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented stored query.
const NAME: &str = "org.example.vitals::latest_blood_pressure";

/// The invented EHR a run binds.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// A run as the Run tab posts it.
#[derive(Serialize)]
struct Run<'a> {
    mode: &'a str,
    version: Option<&'a str>,
    parameters: BTreeMap<&'a str, &'a str>,
    page: u32,
}

/// The body a run sends the CDR (ITS-REST 1.1.0 Query API).
#[derive(Serialize)]
struct Sent<'a> {
    offset: i64,
    fetch: i64,
    query_parameters: Bound<'a>,
}

/// The parameters the run of the test binds, a number among them.
#[derive(Serialize)]
struct Bound<'a> {
    ehr_id: &'a str,
    limit: u32,
}

/// Mounts the versions of the invented query.
async fn serve_query(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/definition/query/{NAME}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_stored_queries_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/queries/stored")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_list_names_each_query_once_with_its_latest_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures");
    let page = viewer
        .app
        .get("/queries/stored")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/Stored")
        .equals("queries.state", "read")
        .has_count("queries.value", 4)
        .equals("queries.value.0.namespace", "org.example.census")
        .equals("queries.value.2.qualified", NAME)
        .equals("queries.value.2.name", "latest_blood_pressure")
        .equals("queries.value.2.version", "1.1.0")
        .equals("queries.value.2.versions", 2)
        .equals("queries.value.2.parameters.0", "ehr_id")
        .equals("queries.value.2.parameters.1", "since");
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/query"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/queries/stored")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("queries.state", "failed")
        .equals("queries.failure.kind", "forbidden")
        .equals("queries.failure.status", 403);
}

#[tokio::test]
async fn a_query_holds_its_own_versions_highest_first_and_no_other_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_query(&viewer).await;
    let page = viewer
        .app
        .get(format!("/queries/stored/{NAME}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/StoredQuery/Definition")
        .equals("query.value.qualified", NAME)
        .equals("query.value.kind", "AQL")
        .has_count("query.value.versions", 2)
        .equals("query.value.versions.0.version", "1.1.0")
        .equals("query.value.versions.1.version", "1.0.0")
        .has_count("query.value.versions.1.parameters", 1);
}

#[tokio::test]
async fn a_name_the_cdr_holds_no_version_of_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/openehr/v1/definition/query/org.example::absent",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw("[]", "application/json"))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/queries/stored/org.example::absent/versions")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_name_outside_the_grammar_is_not_found_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path_regex("/definition/query/"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/queries/stored/org.example::a%20b")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_run_posts_its_parameters_with_a_number_as_a_number() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_query(&viewer).await;
    Mock::given(method("POST"))
        .and(path(format!("/ferroehr/rest/openehr/v1/query/{NAME}/1.1")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(Sent {
            offset: 25,
            fetch: 26,
            query_parameters: Bound {
                ehr_id: EHR,
                limit: 10,
            },
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query-run.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post(format!("/queries/stored/{NAME}/run"))
        .json(Run {
            mode: "prefix",
            version: Some("1.1"),
            parameters: BTreeMap::from([("ehr_id", EHR), ("limit", "10"), ("since", " ")]),
            page: 1,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Queries/StoredQuery/Run")
        .equals("run.state", "read")
        .equals("run.value.columns.1", "systolic")
        .has_count("run.value.rows", 6)
        .equals("run.value.page", 1)
        .equals("run.value.more", false)
        .equals("run.value.unordered", false)
        .equals(
            "run.value.request",
            format!("POST /query/{NAME}/1.1").as_str(),
        );
}

/// The body of a run without a window or parameters.
#[derive(Serialize)]
struct Bare {}

/// `fetch` "cannot be combined with AQL-top" (ITS-REST 1.1.0 `query/Request.md`).
#[tokio::test]
async fn a_stored_query_with_top_is_sent_without_a_window() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/definition/query/{NAME}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            format!(
                r#"[{{"name":"{NAME}","type":"AQL","version":"1.0.0","saved":"2026-11-02T10:00:00Z",
                    "q":"SELECT TOP 5 c/uid/value FROM EHR e CONTAINS COMPOSITION c"}}]"#
            ),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/ferroehr/rest/openehr/v1/query/{NAME}")))
        .and(body_json(Bare {}))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-query-run.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post(format!("/queries/stored/{NAME}/run"))
        .json(Run {
            mode: "latest",
            version: None,
            parameters: BTreeMap::new(),
            page: 2,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("run.state", "read")
        .equals("run.value.page", 0)
        .equals("run.value.windowed", true)
        .equals("run.value.unordered", true);
}

#[tokio::test]
async fn a_version_that_matches_none_is_refused_and_does_not_run() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_query(&viewer).await;
    Mock::given(method("POST"))
        .and(path_regex("/openehr/v1/query/"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for (mode, version) in [("prefix", "2"), ("prefix", "1.2"), ("exact", "1.1.1")] {
        viewer
            .app
            .post(format!("/queries/stored/{NAME}/run"))
            .header(
                "referer",
                format!("http://localhost/queries/stored/{NAME}/run"),
            )
            .json(Run {
                mode,
                version: Some(version),
                parameters: BTreeMap::new(),
                page: 0,
            })
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("version", "none")]);
    }
}

#[tokio::test]
async fn a_prefix_outside_the_grammar_is_refused_on_the_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post(format!("/queries/stored/{NAME}/run"))
        .header(
            "referer",
            format!("http://localhost/queries/stored/{NAME}/run"),
        )
        .json(Run {
            mode: "prefix",
            version: Some("1.1.0"),
            parameters: BTreeMap::new(),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("version", "prefix")]);
}

#[tokio::test]
async fn a_run_the_cdr_refuses_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_query(&viewer).await;
    Mock::given(method("POST"))
        .and(path(format!("/ferroehr/rest/openehr/v1/query/{NAME}")))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post(format!("/queries/stored/{NAME}/run"))
        .json(Run {
            mode: "latest",
            version: None,
            parameters: BTreeMap::new(),
            page: 0,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("run.state", "failed")
        .equals("run.failure.kind", "refused")
        .equals("run.failure.status", 400);
}

#[tokio::test]
async fn a_delete_removes_one_version_through_the_admin_api() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/admin/query/{NAME}/1.1.0"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/queries/stored/{NAME}/versions/1.1.0"))
        .header(
            "referer",
            format!("http://localhost/queries/stored/{NAME}/versions"),
        )
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/queries/stored");
}

#[tokio::test]
async fn a_delete_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/queries/stored/{NAME}/versions/1.1.0"))
        .header(
            "referer",
            format!("http://localhost/queries/stored/{NAME}/versions"),
        )
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}
