// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The purpose of use the viewer declares on a user's requests
//! (`[cdr] purpose_of_use`), in the header a `wiremock` CDR names at
//! `GET extensions/v1/access/purposes`.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer};

/// Where the CDR lists the purposes it accepts.
const PURPOSES: &str = "/ferroehr/rest/extensions/v1/access/purposes";

/// A purposes answer that names a header of the deployment's own.
const LISTED: &str = r#"{
    "header": "x-example-purpose",
    "reason_header": "x-example-reason",
    "system": "http://terminology.hl7.org/CodeSystem/v3-ActReason",
    "codes": [{ "code": "TREAT", "display": "treatment" }]
}"#;

/// Answers the purposes read with `answer`.
async fn serve_purposes(viewer: &Viewer, answer: ResponseTemplate) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(PURPOSES))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// How often the viewer asked for the purposes.
async fn asked(viewer: &Viewer) -> usize {
    let requests = viewer.cdr.received_requests().await;
    requests.map_or(0, |requests| {
        requests
            .iter()
            .filter(|request| request.url.path() == PURPOSES)
            .count()
    })
}

/// The value of the header `name` on each request to the openEHR API.
async fn declared(viewer: &Viewer, name: &str) -> Vec<Option<String>> {
    let requests = viewer
        .cdr
        .received_requests()
        .await
        .expect("the stub records its requests");
    requests
        .iter()
        .filter(|request| request.url.path().contains("/openehr/v1/"))
        .map(|request| {
            request
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        })
        .collect()
}

#[tokio::test]
async fn every_request_declares_the_purpose_in_the_header_the_cdr_names() {
    let viewer = Viewer::declaring("TREAT").await.expect("the viewer starts");
    serve_purposes(
        &viewer,
        ResponseTemplate::new(200).set_body_raw(LISTED, "application/json"),
    )
    .await;
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia().equals("dashboard.ehrs.state", "read");
    let first = asked(&viewer).await;
    assert!(first > 0, "the viewer asks the CDR for the header");
    viewer
        .app
        .get("/")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
    assert_eq!(asked(&viewer).await, first, "the header is held");
    let sent = declared(&viewer, "x-example-purpose").await;
    assert!(!sent.is_empty(), "the overview reads the openEHR API");
    assert!(
        sent.iter().all(|value| value.as_deref() == Some("TREAT")),
        "every request declares the purpose: {sent:?}"
    );
}

#[tokio::test]
async fn a_viewer_with_no_purpose_configured_asks_for_none_and_declares_none() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    serve_purposes(
        &viewer,
        ResponseTemplate::new(200).set_body_raw(LISTED, "application/json"),
    )
    .await;
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .get("/")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
    assert_eq!(asked(&viewer).await, 0);
    let sent = declared(&viewer, "x-example-purpose").await;
    assert!(sent.iter().all(Option::is_none), "no request declares one");
}

#[tokio::test]
async fn a_cdr_that_keeps_no_access_log_is_read_without_a_purpose() {
    let viewer = Viewer::declaring("TREAT").await.expect("the viewer starts");
    serve_purposes(&viewer, ResponseTemplate::new(404)).await;
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia().equals("dashboard.ehrs.state", "read");
}

#[tokio::test]
async fn a_purposes_read_the_cdr_fails_is_drawn_as_the_failure_of_the_read() {
    let viewer = Viewer::declaring("TREAT").await.expect("the viewer starts");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(PURPOSES))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_inertia()
        .equals("dashboard.ehrs.state", "failed")
        .equals("dashboard.ehrs.failure.status", 503);
    let sent = declared(&viewer, "x-example-purpose").await;
    assert!(
        sent.is_empty(),
        "nothing is read without the purpose the operator configured"
    );
}

#[tokio::test]
async fn the_settings_say_when_the_purposes_do_not_read() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_purposes(&viewer, ResponseTemplate::new(503)).await;
    let page = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("purposes.state", "failed")
        .equals("purposes.failure.status", 503);
}
