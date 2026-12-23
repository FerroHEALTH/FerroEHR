// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The user's sign-in and the gate in front of every page.

use std::collections::BTreeMap;

use app::config::Config;
use ferrohealth_smart::jws::algorithm::Algorithm;
use laravel::testing::MakesHttpRequests as _;

use crate::provider::Provider;
use crate::support::{SESSION_COOKIE, Viewer};

#[tokio::test]
async fn a_guest_is_sent_to_the_sign_in_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get("/").await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_cookie_that_names_no_session_is_sent_to_the_expired_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/")
        .cookie(SESSION_COOKIE, "synthetic-ended-session")
        .await
        .assert_redirect_to("/session-expired");
}

#[tokio::test]
async fn the_sign_in_page_is_its_inertia_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    page.assert_ok();
    page.assert_inertia().component("Auth/SignIn");
}

#[tokio::test]
async fn the_sign_in_page_shows_no_account_an_operator_did_not_configure() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    let page = page.assert_inertia();
    page.equals("offer.basic", true);
    page.missing("offer.demo_account");
}

#[tokio::test]
async fn the_hosted_sandbox_shows_its_demo_account() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../deploy/hosted/ferroehr-viewer.sandbox.toml");
    let text = std::fs::read_to_string(file).expect("the posture reads");
    let posture = Config::from_sources(Some(&text), &BTreeMap::new()).expect("the posture loads");
    let viewer = Viewer::signing_in(posture.sign_in)
        .await
        .expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    page.assert_inertia()
        .equals("offer.demo_account.username", "ferroehr")
        .equals("offer.demo_account.password", "ferroehr")
        .equals(
            "offer.demo_account.note",
            "Demo data only, reset every night.",
        )
        .equals("offer.demo_account.links.0.label", "API reference")
        .equals("offer.demo_account.links.1.label", "Documentation");
}

#[tokio::test]
async fn a_signed_in_user_is_sent_home_from_the_sign_in_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .get("/sign-in")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/");
}

#[tokio::test]
async fn the_signed_out_and_expired_pages_clear_the_history() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for (path, component) in [
        ("/signed-out", "Auth/SignedOut"),
        ("/session-expired", "Auth/SessionExpired"),
    ] {
        let page = viewer.app.get(path).await;
        page.assert_ok();
        let page = page.assert_inertia();
        page.component(component);
        assert!(page.page().clear_history, "{path} clears the history");
    }
}

#[tokio::test]
async fn a_sign_out_ends_the_session() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post("/logout")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_cookie_expired(SESSION_COOKIE);
    viewer
        .app
        .get("/")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/session-expired");
}

#[tokio::test]
async fn an_unknown_path_answers_the_not_found_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/no-such-page").await;
    page.assert_not_found();
    page.assert_inertia().component("Error");
}

/// A page of an invented record, with a query.
const PAGE: &str = "/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions?page=1";

/// [`PAGE`] as the value of a query parameter.
const ENCODED: &str =
    "%2Fpatients%2F7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821%2Fcompositions%3Fpage%3D1";

#[tokio::test]
async fn a_page_asked_for_without_a_session_is_carried_to_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(PAGE)
        .await
        .assert_redirect_to(format!("/sign-in?return={ENCODED}"));
    viewer
        .app
        .get(PAGE)
        .cookie(SESSION_COOKIE, "synthetic-ended-session")
        .await
        .assert_redirect_to(format!("/session-expired?return={ENCODED}"));
    for at in ["/sign-in", "/session-expired"] {
        viewer
            .app
            .get(format!("{at}?return={ENCODED}"))
            .await
            .assert_inertia()
            .equals("back", PAGE);
    }
}

#[tokio::test]
async fn a_write_without_a_session_returns_to_the_page_it_was_sent_from() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let write = "/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/status";
    viewer
        .app
        .put(write)
        .header("x-viewer-page", PAGE)
        .cookie(SESSION_COOKIE, "synthetic-ended-session")
        .await
        .assert_redirect_to(format!("/session-expired?return={ENCODED}"));
    viewer
        .app
        .put(write)
        .cookie(SESSION_COOKIE, "synthetic-ended-session")
        .await
        .assert_redirect_to("/session-expired");
}

#[tokio::test]
async fn a_return_to_another_origin_or_to_the_sign_in_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for refused in [
        "https%3A%2F%2Felsewhere.example%2F",
        "%2F%2Felsewhere.example%2F",
        "%2F%5Celsewhere.example",
        "%2Fsign-in",
        "%2Fsession-expired%3Freturn%3D%252F",
        "%2Fsigned-out",
        "%2Flogin",
        "%2Flogout",
    ] {
        viewer
            .app
            .get(format!("/sign-in?return={refused}"))
            .await
            .assert_inertia()
            .equals("back", Option::<String>::None);
    }
}

#[tokio::test]
async fn a_signed_in_user_is_sent_to_the_page_the_sign_in_names() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .get(format!("/sign-in?return={ENCODED}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(PAGE);
}

#[tokio::test]
async fn the_provider_sign_in_ends_on_the_page_it_was_begun_for() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (_, answers) = viewer
        .sign_in_for(ENCODED)
        .await
        .expect("the user signs in");
    answers
        .last()
        .expect("the callback's answer")
        .assert_redirect_to(PAGE);
}

#[tokio::test]
async fn a_list_of_ml_dsa_alone_takes_no_classical_id_token() {
    let post_quantum = Provider::post_quantum().await.expect("a provider");
    let viewer = Viewer::verifying(post_quantum, vec![Algorithm::MlDsa65])
        .await
        .expect("the viewer starts");
    viewer.sign_in().await.expect("an ML-DSA-65 token signs in");

    let classical = Provider::start().await.expect("a provider");
    let viewer = Viewer::verifying(classical, vec![Algorithm::MlDsa65])
        .await
        .expect("the viewer starts");
    let refused = viewer.sign_in().await.expect_err("an ES256 token");
    assert_eq!(refused.to_string(), "a session cookie", "no session begins");
}
