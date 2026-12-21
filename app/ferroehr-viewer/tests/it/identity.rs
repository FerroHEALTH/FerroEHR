// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity feed: the refused messages listed, retried and settled.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json_string, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The second message of the fixture.
const MESSAGE: &str = "0196f1f5-1d2e-7c3b-8a4f-5e6d7c8b9a0f";

#[tokio::test]
async fn the_feed_lists_each_refused_message_as_counts() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/pmir/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("pmir-messages.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/server/identity")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Server/Identity")
        .equals("messages.value.1.messageId", MESSAGE)
        .equals("messages.value.1.reason", "merge-of-two-records")
        .equals("messages.value.1.identities", 2)
        .equals("messages.value.1.splits.0.identifiers", 2)
        .missing("messages.value.1.splits.0.person");
}

#[tokio::test]
async fn a_feed_the_cdr_refuses_is_drawn_as_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/pmir/messages"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/server/identity")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("messages.state", "failed")
        .equals("messages.failure.status", 404);
}

#[tokio::test]
async fn a_retry_applies_the_message_again() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/admin/pmir/messages/{MESSAGE}/retry"
        )))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/server/identity/{MESSAGE}/retry"))
        .header("referer", "http://localhost/server/identity")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/server/identity");
}

#[tokio::test]
async fn a_settlement_posts_the_decision_and_the_reason() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/admin/pmir/messages/{MESSAGE}/settle"
        )))
        .and(body_json_string(
            r#"{"decision":"lift-splits","reason":"The registry corrected it."}"#,
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/server/identity/{MESSAGE}/settle"))
        .header("referer", "http://localhost/server/identity")
        .form(BTreeMap::from([
            ("decision", "lift-splits"),
            ("reason", " The registry corrected it. "),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/server/identity");
}

#[tokio::test]
async fn a_settlement_without_a_reason_is_refused_on_the_dialog() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post(format!("/server/identity/{MESSAGE}/settle"))
        .header("referer", "http://localhost/server/identity")
        .form(BTreeMap::from([("decision", "discard"), ("reason", "   ")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("reason", "reason")]);
}

#[tokio::test]
async fn a_settlement_the_cdr_refuses_names_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/admin/pmir/messages/{MESSAGE}/settle"
        )))
        .respond_with(ResponseTemplate::new(409))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/server/identity/{MESSAGE}/settle"))
        .header("referer", "http://localhost/server/identity")
        .form(BTreeMap::from([
            ("decision", "discard"),
            ("reason", "Closed by hand."),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("cdr", "refused:409")]);
}
