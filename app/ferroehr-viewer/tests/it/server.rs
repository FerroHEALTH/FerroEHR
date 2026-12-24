// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server overview over a `wiremock` CDR: the full status, the readiness
//! and the build come from the CDR's management surface on its origin
//! (`GET /management/status`, `/health` and `/info`, the CDR's own
//! extension), each read standing alone.

use laravel::testing::MakesHttpRequests as _;
use serde_json::{Value, json};
use wiremock::matchers::{
    body_string_contains, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// Answers `GET {at}` with the fixture `name` and `status`.
async fn serve(viewer: &Viewer, at: &str, status: u16, name: &str) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(
            ResponseTemplate::new(status)
                .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_server_overview_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/server")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_overview_lists_the_open_safeguards_first_with_the_components_and_build() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/management/status", 200, "management-status.json").await;
    serve(&viewer, "/management/health", 200, "management-health.json").await;
    serve(&viewer, "/management/info", 200, "management-info.json").await;
    let page = viewer
        .app
        .get("/server")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Overview")
        .equals("status.state", "read")
        .equals("status.value.deployment.profile", "production")
        .equals(
            "status.value.safeguards.0.token",
            "migrate_on_runtime_credential",
        )
        .equals("status.value.safeguards.0.standing", "open")
        .equals("status.value.safeguards.1.standing", "open")
        .equals("status.value.safeguards.2.token", "shared_cluster")
        .equals("status.value.safeguards.2.standing", "accepted")
        .equals("status.value.safeguards.3.standing", "closed")
        .equals("status.value.licence.notAfter", "2027-12-31")
        .equals("status.value.support.ends", "2028-06")
        .equals("readiness.value.state", "degraded")
        .has_count("readiness.value.indicators", 5)
        .equals("build.value.commit", "4f1c2a9")
        .equals("build.value.spec.rm", "1.1.0");
}

#[tokio::test]
async fn a_cdr_that_is_not_ready_still_names_its_components() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/management/health", 503, "management-health.json").await;
    let page = viewer
        .app
        .get("/server")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("readiness.state", "read")
        .has_count("readiness.value.indicators", 5);
}

#[tokio::test]
async fn an_endpoint_the_deployment_has_not_opted_in_is_drawn_as_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/management/info", 200, "management-info.json").await;
    Mock::given(method("GET"))
        .and(path("/management/status"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/server")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("status.state", "failed")
        .equals("status.failure.status", 403)
        .equals("readiness.state", "failed")
        .equals("readiness.failure.status", 404)
        .equals("build.state", "read");
}

#[tokio::test]
async fn the_health_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/server/health")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_health_page_names_each_check_and_whether_the_cdr_answers() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/ferroehr/rest/status", 200, "status.json").await;
    serve(&viewer, "/management/health", 503, "management-health.json").await;
    let page = viewer
        .app
        .get("/server/health")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Health")
        .equals("live.value", true)
        .equals("readiness.value.phase", "serving")
        .equals("readiness.value.indicators.1.detail", "380 ms, queue 12");
}

#[tokio::test]
async fn a_cdr_that_does_not_answer_is_drawn_as_down_beside_its_failed_health() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/server/health")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("live.state", "failed")
        .equals("readiness.state", "failed");
}

#[tokio::test]
async fn the_repository_names_its_identity_and_counts_what_it_holds() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/ferroehr/rest/extensions/v1/admin/config",
        200,
        "admin-config.json",
    )
    .await;
    serve(
        &viewer,
        "/ferroehr/rest/extensions/v1/admin/report/composition_version/count",
        200,
        "report-composition-versions.json",
    )
    .await;
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/extensions/v1/admin/report/contribution/count",
        ))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_string_contains("FROM PARTY p"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r##"{"q":"SELECT COUNT(p/uid/value) FROM PARTY p","columns":[{"name":"#0"}],"rows":[[1206]]}"##,
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/server/repository")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Repository")
        .equals("identity.value.systemId", "cdr.example.org")
        .equals("identity.value.profile", "sandbox")
        .equals("versions.value", 1_204_880)
        .equals("parties.value", 1_206)
        .equals("contributions.state", "failed")
        .equals("contributions.failure.status", 403);
}

#[tokio::test]
async fn the_integrity_page_runs_no_sweep_until_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/server/integrity")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia().component("Server/Integrity");
}

/// Posts a sweep over `ehr` to the viewer, for which the CDR answers `answer`,
/// and returns the lines the viewer answers.
async fn swept(ehr: &str, answer: ResponseTemplate) -> Vec<Value> {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let asked = Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/integrity/verify"))
        .and(header("accept", "application/x-ndjson"));
    let asked = if ehr.is_empty() {
        asked.and(query_param_is_missing("ehr_id"))
    } else {
        asked.and(query_param("ehr_id", ehr))
    };
    asked
        .respond_with(answer)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/server/integrity")
        .json(&json!({ "ehr": ehr }))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

/// A stream of the CDR: `lines`, one JSON object each.
fn stream(lines: &[Value]) -> ResponseTemplate {
    let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
    ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson")
}

#[tokio::test]
async fn a_sweep_over_one_ehr_names_each_mismatch() {
    let object = "8849182c-82ad-4088-a07f-48ead4180515";
    let steps = swept(
        "7d2f9a1c-0b1e-4c2d-9f3a-5e6b7c8d9e0f",
        stream(&[
            json!({"type": "mismatch", "vo_id": object, "sys_version": 2,
                   "kind": "COMPOSITION", "defect": "content_differs"}),
            json!({"type": "progress", "versions_checked": 500, "versions_with_body": 498,
                   "versions_without_body": 2, "mismatch_count": 1}),
            json!({"type": "summary", "versions_checked": 1_203_962, "versions_with_body": 1_203_960,
                   "versions_without_body": 2, "mismatch_count": 1, "elapsed_ms": 2_460_000}),
        ]),
    )
    .await;
    assert_eq!(
        steps,
        [
            json!({"state": "mismatch", "found": {
                "object": object, "version": 2, "kind": "COMPOSITION", "defect": "content_differs"}}),
            json!({"state": "running", "checked": 500, "mismatchCount": 1}),
            json!({"state": "read", "value": {
                "checked": 1_203_962, "withBody": 1_203_960, "mismatchCount": 1, "elapsedMs": 2_460_000}}),
        ]
    );
}

#[tokio::test]
async fn a_sweep_without_its_last_line_is_stopped_and_no_pass() {
    let progress = json!({"type": "progress", "versions_checked": 500, "versions_with_body": 500,
                          "versions_without_body": 0, "mismatch_count": 0});
    let error = json!({"type": "error", "message": "the sweep failed before it completed"});
    for lines in [vec![progress.clone()], vec![progress, error]] {
        assert_eq!(
            swept("", stream(&lines)).await,
            [
                json!({"state": "running", "checked": 500, "mismatchCount": 0}),
                json!({"state": "stopped"}),
            ]
        );
    }
}

#[tokio::test]
async fn a_sweep_scope_that_is_not_an_ehr_id_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post("/server/integrity")
        .header("referer", "http://localhost/server/integrity")
        .form(std::collections::BTreeMap::from([("ehr", "not-an-id")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("ehr", "uuid")]);
}

#[tokio::test]
async fn a_sweep_the_cdr_refuses_is_drawn_as_its_refusal() {
    assert_eq!(
        swept("", ResponseTemplate::new(404)).await,
        [json!({"state": "failed", "failure": {"kind": "refused", "status": 404}})]
    );
}

#[tokio::test]
async fn the_api_page_names_the_interfaces_and_the_smart_configuration() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/management/info", 200, "management-info.json").await;
    serve(
        &viewer,
        "/ferroehr/rest/.well-known/smart-configuration",
        200,
        "smart-configuration.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/api")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Api")
        .equals("bases.openehr", "/ferroehr/rest/openehr/v1")
        .equals("bases.management", "/management")
        .equals("smart.value.issuer", "https://auth.example.org")
        .equals("smart.value.challengeMethods.0", "S256")
        .has("build.value.spec.itsRest")
        .missing("smart.value.tokenEndpoint");
}

#[tokio::test]
async fn an_api_page_without_smart_draws_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, "/management/info", 200, "management-info.json").await;
    let page = viewer
        .app
        .get("/server/api")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("smart.state", "failed")
        .equals("smart.failure.status", 404);
}

#[tokio::test]
async fn the_metrics_page_reads_each_exported_metric() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/management/metrics",
        200,
        "management-metrics.json",
    )
    .await;
    serve(
        &viewer,
        "/management/metrics/db_pool_connections",
        200,
        "management-metric-pool.json",
    )
    .await;
    serve(
        &viewer,
        "/management/metrics/http_server_active_requests",
        200,
        "management-metric-active.json",
    )
    .await;
    serve(
        &viewer,
        "/management/metrics/http_server_request_duration_seconds",
        200,
        "management-metric-duration.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/metrics")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Metrics")
        .equals("metrics.value.traffic.requests", 147_867.0)
        .equals("metrics.value.traffic.errors", 168.0)
        .equals("metrics.value.traffic.routes.0.template", "/query/aql")
        .equals("metrics.value.gauges.0.labels", "pool=runtime, state=idle")
        .has_count("metrics.value.gauges", 5)
        .satisfies("prometheus", |url: String| {
            url.ends_with("/management/prometheus")
        });
}

#[tokio::test]
async fn a_metric_the_cdr_refuses_draws_the_page_as_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/management/metrics",
        200,
        "management-metrics.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/metrics")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("metrics.state", "failed")
        .equals("metrics.failure.status", 404);
}
