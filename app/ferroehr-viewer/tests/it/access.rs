// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access settings over a `wiremock` CDR: the page reads the
//! current `EHR_ACCESS` and its revision history from the CDR's extension
//! routes and draws the directives of its `ACCESS_DIRECTIVE_SETTINGS`.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The `EHR_ACCESS` of the invented EHR at the CDR.
fn access_path() -> String {
    format!("/ferroehr/rest/extensions/v1/ehr/{EHR}/ehr_access")
}

/// Mounts the record's reads and the revision history of its settings.
async fn serve_access(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/ehr/{EHR}/versioned_ehr_access/revision_history"
        )))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(
                fixture("ehr-access-history.json").expect("a fixture"),
                "application/json",
            ),
        )
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_access_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_access_page_draws_each_directive_and_the_versions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("ehr-access.json").expect("a fixture"), "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Access")
        .equals("settings.state", "read")
        .equals("settings.value.kind", "directives")
        .equals("settings.value.number", 2)
        .equals("settings.value.defaultAccess", "open")
        .has_count("settings.value.directives", 3)
        .equals("settings.value.directives.0.name", "Mental health notes hidden")
        .equals("settings.value.directives.0.kind", "restriction")
        .equals("settings.value.directives.0.effect", "deny")
        .equals("settings.value.directives.0.covers.0.0.kind", "sensitivities")
        .equals("settings.value.directives.0.covers.0.0.values.0", "mental health")
        .equals("settings.value.directives.0.from", "2026-11-30T00:00:00Z")
        .equals("settings.value.directives.0.until", Option::<String>::None)
        .equals("settings.value.directives.0.emergency", true)
        .equals("settings.value.directives.1.purposes.0", "research")
        .has_count("settings.value.directives.1.covers", 0)
        .equals("settings.value.directives.2.names.0.0.kind", "party")
        .has_count("revisions.value", 2)
        .equals("revisions.value.0.number", 2);
}

#[tokio::test]
async fn settings_the_cdr_refuses_are_drawn_as_their_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("settings.state", "failed")
        .equals("settings.failure.kind", "refused")
        .equals("settings.failure.status", 404)
        .equals("revisions.state", "read");
}

#[tokio::test]
async fn settings_of_another_scheme_are_named_and_not_read() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let mut access: serde_json::Value =
        serde_json::from_str(&fixture("ehr-access.json").expect("a fixture")).expect("JSON");
    access["settings"] = serde_json::json!({ "_type": "EXAMPLE_SCHEME", "rules": [] });
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_json(access))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("settings.value.kind", "other")
        .equals("settings.value.scheme", "EXAMPLE_SCHEME");
}

#[tokio::test]
async fn directive_settings_that_do_not_read_are_drawn_as_unreadable() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let mut access: serde_json::Value =
        serde_json::from_str(&fixture("ehr-access.json").expect("a fixture")).expect("JSON");
    access["settings"] = serde_json::json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "directives": "none" });
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_json(access))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("settings.state", "failed")
        .equals("settings.failure.kind", "unreadable");
}
