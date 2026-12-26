// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's contributions over a `wiremock` CDR: the page reads the
//! contributions of the window and the names of the composition versions with
//! one AQL query each, and each contribution's versions.

use app::cdr::contributions::{COMMITTED_SINCE, NAMES_SINCE};
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The part of a query's body a mock matches.
#[derive(Serialize)]
struct Asked<'a> {
    q: &'a str,
}

/// Answers `GET` at `at` with the fixture `name`.
async fn answer(viewer: &Viewer, at: String, name: &str) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the list, the two contributions in the window and the names.
async fn serve_contributions(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked { q: COMMITTED_SINCE }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("contributions-since.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let one = format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/contribution");
    answer(
        viewer,
        format!("{one}/c7e2d1f0-4a5b-4c6d-8e7f-90a1b2c3a4b1"),
        "contribution-composition.json",
    )
    .await;
    answer(
        viewer,
        format!("{one}/f4d8a0b1-2c3d-4e5f-8a9b-0c1d2e3f02ac"),
        "contribution-status.json",
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked { q: NAMES_SINCE }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("contribution-names.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_contributions_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/contributions"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_window_lists_each_contribution_with_its_versions_by_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_contributions(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/contributions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Contributions")
        .equals("contributions.state", "read")
        .equals("contributions.value.days", 30)
        .equals("contributions.value.capped", false)
        .has_count("contributions.value.rows", 2)
        .equals("contributions.value.rows.0.committer", "Sam Example")
        .equals("contributions.value.rows.0.change", "creation")
        .equals("contributions.value.rows.0.byPerson", false)
        .equals("contributions.value.rows.1.byPerson", true)
        .equals(
            "contributions.value.rows.0.versions.value.0.kind",
            "composition",
        )
        .equals(
            "contributions.value.rows.0.versions.value.0.name",
            "Vital signs",
        )
        .equals(
            "contributions.value.rows.1.versions.value.0.kind",
            "ehrStatus",
        );
}

#[tokio::test]
async fn a_contribution_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/contribution/f4d8a0b1-2c3d-4e5f-8a9b-0c1d2e3f02ac"
        )))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    serve_contributions(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/contributions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("contributions.value.rows.0.versions.state", "read")
        .equals("contributions.value.rows.1.versions.state", "failed")
        .equals("contributions.value.rows.1.versions.failure.status", 403);
}

/// The contribution that created a record commits its `EHR_ACCESS` too, so the
/// CDR answers it as unknown to a user who may not read those settings.
#[tokio::test]
async fn a_contribution_that_reads_as_absent_is_not_listed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/contribution/f4d8a0b1-2c3d-4e5f-8a9b-0c1d2e3f02ac"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    serve_contributions(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/contributions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("contributions.state", "read")
        .has_count("contributions.value.rows", 1)
        .equals("contributions.value.rows.0.versions.state", "read");
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked { q: COMMITTED_SINCE }))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/contributions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("contributions.state", "failed")
        .equals("contributions.failure.kind", "forbidden");
}
