// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy page over a `wiremock` CDR: the policy in force and its
//! version, read from `GET extensions/v1/admin/access_policy/history`.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The policy's version history.
const HISTORY: &str = "/ferroehr/rest/extensions/v1/admin/access_policy/history";

/// Mounts the history with `answer`.
async fn serve_history(viewer: &Viewer, answer: ResponseTemplate) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(HISTORY))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_access_policy_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/access-policy")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_draws_the_members_of_the_newest_policy() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_history(
        &viewer,
        ResponseTemplate::new(200).set_body_raw(
            fixture("access-policy-history.json").expect("a fixture"),
            "application/json",
        ),
    )
    .await;
    let page = viewer
        .app
        .get("/access-policy")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Policy")
        .equals("policy.state", "read")
        .equals("policy.value.number", 2)
        .equals("policy.value.commit.committed", "2026-12-02T09:30:00Z")
        .equals("policy.value.commit.committer", "Sam Example")
        .equals("policy.value.care.required", false)
        .equals("policy.value.care.grace", "P14D")
        .equals("policy.value.purposeRequired", false)
        .equals("policy.value.grounds.0.purposes.0", "treatment")
        .equals("policy.value.grounds.0.emergency", false)
        .has_count("policy.value.grounds.0.names", 0)
        .equals("policy.value.grounds.1.emergency", true)
        .equals("policy.value.classifications.0.name", "Mental health notes")
        .equals(
            "policy.value.classifications.0.data.0.values.0",
            "openEHR-EHR-COMPOSITION.mental_health_note.v1",
        )
        .equals("policy.value.concealed.0", "very restricted")
        .equals(
            "policy.value.logRestrictions.0.withheld.0",
            "accessor_roles",
        )
        .equals("policy.value.logRetention.period", "P5Y")
        .has_count("policy.value.undrawn", 0);
}

#[tokio::test]
async fn no_committed_policy_is_drawn_as_none() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_history(
        &viewer,
        ResponseTemplate::new(200).set_body_raw("[]", "application/json"),
    )
    .await;
    let page = viewer
        .app
        .get("/access-policy")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("policy.state", "read")
        .equals("policy.value", serde_json::Value::Null);
}

#[tokio::test]
async fn a_policy_the_cdr_refuses_is_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_history(&viewer, ResponseTemplate::new(403)).await;
    let page = viewer
        .app
        .get("/access-policy")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 403);
}

#[tokio::test]
async fn a_policy_the_cdr_cannot_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_history(&viewer, ResponseTemplate::new(503)).await;
    let page = viewer
        .app
        .get("/access-policy")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("policy.state", "failed")
        .equals("policy.failure.status", 503);
}

/// Mounts the two versions of the policy.
async fn serve_versions(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    serve_history(
        viewer,
        ResponseTemplate::new(200)
            .set_body_raw(fixture("access-policy-history.json")?, "application/json"),
    )
    .await;
    Ok(())
}

#[tokio::test]
async fn the_versions_say_what_each_changed_of_the_one_before() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_versions(&viewer).await.expect("the versions mount");
    let page = viewer
        .app
        .get("/access-policy/versions")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/PolicyVersions")
        .equals("versions.state", "read")
        .equals("versions.value.0.number", 2)
        .equals("versions.value.0.live", true)
        .equals("versions.value.0.commit.committer", "Sam Example")
        .equals(
            "versions.value.0.changes.0.member",
            "care_relationship_required",
        )
        .equals("versions.value.0.changes.0.was.0.value", "true")
        .equals("versions.value.0.changes.0.now.0.value", "false")
        .equals("versions.value.0.changes.1.member", "classifications")
        .equals("versions.value.0.changes.1.item", "Mental health notes")
        .equals("versions.value.1.number", 1)
        .equals("versions.value.1.live", false)
        .equals("versions.value.1.changes", serde_json::Value::Null);
}

#[tokio::test]
async fn a_past_version_is_drawn_as_it_was_committed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_versions(&viewer).await.expect("the versions mount");
    let page = viewer
        .app
        .get("/access-policy/versions/1")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/PolicyVersion")
        .equals("number", 1)
        .equals("version.value.row.live", false)
        .equals("version.value.policy.care.grace", "P14D")
        .equals("version.value.policy.classifications", Vec::<()>::new())
        .has_count("version.value.policy.rules.0.names", 2)
        .has_count("version.value.policy.rules.0.names.0", 2)
        .equals("version.value.policy.rules.0.names.0.0.kind", "role")
        .equals(
            "version.value.policy.rules.0.names.0.1.values.0",
            "emergency department",
        )
        .equals("version.value.policy.rules.0.names.1.0.kind", "care_roles")
        .equals("version.value.policy.rules.0.operations.0", "export")
        .equals("version.value.policy.rules.0.covers.0.0.kind", "archetypes")
        .equals("version.value.policy.rules.0.until", "2027-05-01T00:00:00Z")
        .equals("version.value.policy.rules.0.exceptions.0.effect", "permit")
        .equals("version.value.policy.rules.0.undrawn.0", "legal_grounds")
        .equals("version.value.policy.rules.1.purposes.0", "research")
        .equals("version.value.policy.rules.1.covers.0.0.kind", "origins")
        .equals(
            "version.value.policy.undrawn",
            ["caseload", "episode_shared", "conflict_rules"],
        );
}

#[tokio::test]
async fn a_version_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_versions(&viewer).await.expect("the versions mount");
    viewer
        .app
        .get("/access-policy/versions/3")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}
