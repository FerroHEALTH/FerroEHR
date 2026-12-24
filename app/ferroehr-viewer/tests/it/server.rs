// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server overview over a `wiremock` CDR: the full status, the readiness
//! and the build come from the CDR's management surface on its origin
//! (`GET /management/status`, `/health` and `/info`, the CDR's own
//! extension), each read standing alone.

use laravel::testing::MakesHttpRequests as _;
use serde_json::{Value, json};
use wiremock::matchers::{
    body_json_string, body_string_contains, header, method, path, query_param,
    query_param_is_missing,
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
async fn an_endpoint_that_is_off_is_named_beside_one_that_refuses_the_user() {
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
        .equals("off.0", "health")
        .has_count("off", 1)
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
        .equals("bases.openapi", "/ferroehr/rest/api-docs/openapi.json")
        .equals("bases.openapiUrl", serde_json::Value::Null)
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
        .equals("prometheus", "/management/prometheus");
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

#[tokio::test]
async fn the_logging_page_draws_the_filter_and_the_boot_filter() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/management/loggers",
        200,
        "management-loggers.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/logging")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Logging")
        .equals(
            "loggers.value.filter",
            "info,ferroehr=info,ferroehr::aql=debug,ferroehr_server::http::handlers::openehr::versioned_composition::contribution=trace",
        )
        .equals("loggers.value.boot", "info,ferroehr=info");
}

#[tokio::test]
async fn a_new_filter_is_posted_to_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/management/loggers"))
        .and(body_json_string(r#"{"filter":"info,ferroehr=debug"}"#))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("management-loggers.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put("/server/logging")
        .header("referer", "http://localhost/server/logging")
        .form(std::collections::BTreeMap::from([(
            "filter",
            " info,ferroehr=debug ",
        )]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/server/logging");
}

#[tokio::test]
async fn a_filter_the_cdr_cannot_read_is_refused_on_the_field() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/management/loggers"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put("/server/logging")
        .header("referer", "http://localhost/server/logging")
        .form(std::collections::BTreeMap::from([(
            "filter",
            "ferroehr=!!bad",
        )]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("filter", "invalid")]);
}

#[tokio::test]
async fn a_reset_puts_the_boot_filter_back() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path("/management/loggers"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("management-loggers.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete("/server/logging")
        .header("referer", "http://localhost/server/logging")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/server/logging");
}

#[tokio::test]
async fn loggers_the_deployment_has_not_opted_in_are_drawn_as_their_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/server/logging")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("loggers.state", "failed")
        .equals("loggers.failure.status", 404);
}

#[tokio::test]
async fn a_reset_the_cdr_refuses_names_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path("/management/loggers"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete("/server/logging")
        .header("referer", "http://localhost/server/logging")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn the_activity_page_reads_each_gauge_on_its_own() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/management/metrics/http_server_active_requests",
        200,
        "management-metric-active.json",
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
        "/management/metrics/tokio_alive_tasks",
        200,
        "management-metric-tasks.json",
    )
    .await;
    serve(
        &viewer,
        "/management/metrics/tokio_workers",
        200,
        "management-metric-workers.json",
    )
    .await;
    serve(
        &viewer,
        "/management/metrics/process_resident_memory_bytes",
        200,
        "management-metric-memory.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/activity")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Activity")
        .equals("inFlight.value", 3.0)
        .equals("pools.value.1.name", "runtime")
        .equals("pools.value.1.inUse", 4.0)
        .equals("tasks.value", 412.0)
        .equals("memory.value", 734_003_200.0)
        .equals("queue.state", "failed")
        .equals("queue.failure.status", 404);
}

#[tokio::test]
async fn the_settings_page_lists_each_section_of_the_configuration() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/ferroehr/rest/extensions/v1/admin/config",
        200,
        "admin-config.json",
    )
    .await;
    let page = viewer
        .app
        .get("/settings")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Settings")
        .equals("sections.value.0.name", "api")
        .equals("sections.value.0.entries.0.key", "basic_issuer")
        .equals("sections.value.0.entries.0.value", None::<u8>)
        .equals("sections.value.1.entries.0.key", "arr.url")
        .equals("sections.value.2.entries.0.value", "20")
        .has_count("sections.value", 5);
}

#[tokio::test]
async fn a_configuration_the_cdr_refuses_is_drawn_as_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/config"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/settings")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("sections.state", "failed")
        .equals("sections.failure.status", 405);
}

#[tokio::test]
async fn with_the_management_surface_off_the_public_readiness_answers_without_detail() {
    for status in [200, 503] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve(
            &viewer,
            "/health/readiness",
            status,
            "health-readiness.json",
        )
        .await;
        for (page, off) in [("/server", 3), ("/server/health", 1)] {
            let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
            answer.assert_ok();
            answer
                .assert_inertia()
                .equals("readiness.state", "read")
                .has_count("readiness.value.indicators", 5)
                .missing("readiness.value.indicators.0.detail")
                .has_count("off", off);
        }
        let asked = viewer.cdr.received_requests().await.expect("the requests");
        assert!(
            asked
                .iter()
                .filter(|request| request.url.path() == "/health/readiness")
                .all(|request| !request.headers.contains_key("authorization")),
            "{status}: the public document is read without the user's credential"
        );
    }
}

#[tokio::test]
async fn a_page_names_the_setting_of_each_endpoint_that_is_off() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for (page, endpoint, part) in [
        ("/server/api", "info", "build"),
        ("/server/metrics", "metrics", "metrics"),
        ("/server/activity", "metrics", "inFlight"),
        ("/server/logging", "loggers", "loggers"),
    ] {
        let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
        answer.assert_ok();
        answer
            .assert_inertia()
            .equals("off.0", endpoint)
            .equals(&format!("{part}.failure.kind"), "off");
    }
}

#[tokio::test]
async fn a_gauge_the_cdr_does_not_export_leaves_the_endpoint_on() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        "/management/metrics/db_pool_connections",
        200,
        "management-metric-pool.json",
    )
    .await;
    let page = viewer
        .app
        .get("/server/activity")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("off", 0)
        .equals("pools.state", "read")
        .equals("memory.failure.kind", "off");
}
