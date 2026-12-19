// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What every response keeps: no token, `no-store`, `no-referrer`, the CSP with this
//! request's nonce, and history encryption on every page.

use laravel::testing::MakesHttpRequests as _;

use crate::support::{ACCESS, REFRESH, SESSION_COOKIE, Viewer, carried};

#[tokio::test]
async fn no_answer_of_the_sign_in_or_a_page_carries_a_token() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        let carried = carried(answer);
        for token in [ACCESS, REFRESH] {
            assert!(
                !carried.contains(token),
                "a token reached the browser: {carried}"
            );
        }
    }
    assert!(
        !session.contains(ACCESS) && !session.contains(REFRESH),
        "the session cookie carries an opaque id"
    );
}

#[tokio::test]
async fn every_answer_is_no_store() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(viewer.app.get("/").await);
    answers.push(viewer.app.get("/no-such-page").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        answer.assert_header("cache-control", "no-store");
    }
}

#[tokio::test]
async fn every_answer_sends_no_referrer_and_refuses_framing_and_sniffing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(viewer.app.get("/no-such-page").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        answer.assert_header("referrer-policy", "no-referrer");
        answer.assert_header("x-content-type-options", "nosniff");
        answer.assert_header("x-frame-options", "SAMEORIGIN");
    }
}

#[tokio::test]
async fn a_document_carries_its_nonce_in_the_policy_and_on_its_scripts() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    page.assert_ok();
    let policy = page
        .header("content-security-policy")
        .expect("a policy")
        .to_owned();
    let nonce = policy
        .split("'nonce-")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .expect("a nonce");
    assert!(policy.contains("object-src 'none'"), "{policy}");
    assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
    page.assert_see(&format!("nonce=\"{nonce}\""));
}

#[tokio::test]
async fn every_page_encrypts_its_history() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    assert!(
        page.assert_inertia().page().encrypt_history,
        "the page encrypts its history"
    );
}

#[tokio::test]
async fn the_policy_lets_the_sign_out_form_reach_the_providers_end_session_endpoint() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    let policy = page
        .header("content-security-policy")
        .expect("a policy")
        .to_owned();
    let end_session = url::Url::parse(&viewer.provider.uri()).expect("an endpoint");
    let origin = end_session.origin().ascii_serialization();
    assert!(
        policy.contains(&format!("form-action 'self' {origin};")),
        "{policy}"
    );
}

#[tokio::test]
async fn a_form_another_site_posts_without_the_token_changes_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let forged = viewer
        .app
        .put("/language")
        .header("sec-fetch-site", "cross-site")
        .form(std::collections::BTreeMap::from([("locale", "nl")]))
        .await;
    assert!(
        forged.cookie("ferroehr_viewer_preferences").is_none(),
        "a cross-site form without the CSRF token kept a preference: {}",
        carried(&forged)
    );
}
