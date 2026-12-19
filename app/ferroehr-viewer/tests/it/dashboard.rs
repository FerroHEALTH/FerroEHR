// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dashboard over a `wiremock` CDR: the user's own credential goes to the
//! CDR, each read stands alone, and a failed read is drawn as its failure.

use app::http::handlers::dashboard::DAYS;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

#[tokio::test]
async fn the_dashboard_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get("/").await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_dashboard_reads_the_cdr_with_the_users_token() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/query"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("stored-queries.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Dashboard")
        .equals("dashboard.storedQueries.state", "read")
        .equals("dashboard.storedQueries.value.total", 4);
}

#[tokio::test]
async fn the_dashboard_counts_what_the_cdr_holds() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("dashboard.ehrs.state", "read")
        .equals("dashboard.ehrs.value.total", 12_408)
        .equals("dashboard.ehrs.value.thisWeek", 38)
        .equals("dashboard.compositions.value", 486_213)
        .equals("dashboard.templates.value.adl14", 3)
        .equals("dashboard.templates.value.adl2", 1);
}

#[tokio::test]
async fn the_stored_queries_are_counted_by_namespace_the_largest_first() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia()
        .has_count("dashboard.storedQueries.value.namespaces", 3)
        .equals(
            "dashboard.storedQueries.value.namespaces.0.name",
            "org.example.vitals",
        )
        .equals("dashboard.storedQueries.value.namespaces.0.queries", 2);
}

#[tokio::test]
async fn the_chart_has_one_point_for_each_day_today_last() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let noon: jiff::Timestamp = "2026-12-18T12:00:00Z".parse().expect("a moment");
    viewer.app.travel_to(noon);
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    let last = format!("dashboard.committed.value.{}.day", DAYS - 1);
    page.assert_inertia()
        .equals("dashboard.committed.state", "read")
        .has_count(
            "dashboard.committed.value",
            usize::try_from(DAYS).expect("a count"),
        )
        .equals(&last, "2026-12-18")
        .equals("dashboard.committed.value.0.day", "2026-12-05")
        .equals("dashboard.committed.value.0.committed", 2_914);
}

#[tokio::test]
async fn a_refused_read_is_drawn_as_its_failure_beside_the_others() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/query"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("dashboard.storedQueries.state", "failed")
        .equals("dashboard.storedQueries.failure.kind", "forbidden")
        .equals("dashboard.storedQueries.failure.status", 403)
        .equals("dashboard.ehrs.state", "read");
}

#[tokio::test]
async fn an_unreachable_cdr_fails_every_read_and_the_status_pill() {
    let viewer = Viewer::unreachable().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("cdr.state", "down")
        .equals("dashboard.ehrs.failure.kind", "unreachable")
        .equals("dashboard.committed.state", "failed");
}

#[tokio::test]
async fn the_status_pill_names_the_cdrs_release() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia()
        .equals("cdr.state", "up")
        .equals("cdr.version", "6.0.0")
        .equals("user.via", "provider");
}

#[tokio::test]
async fn the_overview_states_the_cdrs_status_release_and_rest_api() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia()
        .equals("dashboard.server.state", "read")
        .equals("dashboard.server.value.status", "UP")
        .equals("dashboard.server.value.release", "6.0.0")
        .equals("dashboard.server.value.restApi", "1.1.0");
}

#[tokio::test]
async fn an_unreachable_cdr_fails_the_status_card_in_words() {
    let viewer = Viewer::unreachable().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia()
        .equals("dashboard.server.state", "failed")
        .equals("dashboard.server.failure.kind", "unreachable");
}
