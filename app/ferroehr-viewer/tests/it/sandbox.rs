// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox band: a CDR whose public status document declares the
//! `sandbox` profile raises it on every signed-in page, with the count of
//! open production safeguards its full status document names where the user
//! may read it, and a CDR of any other profile raises none.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The full status document on the CDR's management surface.
const FULL_STATUS: &str = "/management/status";

/// Mounts the full status document, answered to the signed-in user only.
async fn serve_full_status(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path(FULL_STATUS))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("full-status.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_sandbox_cdr_raises_the_band_with_its_open_safeguards() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    serve_full_status(&viewer).await;
    for page in ["/", "/help", "/preferences"] {
        let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
        answer.assert_ok();
        answer
            .assert_inertia()
            .equals("cdr.state", "up")
            .equals("cdr.sandbox.open", 2);
    }
}

#[tokio::test]
async fn a_sandbox_cdr_whose_full_status_is_out_of_reach_raises_the_band_without_a_count() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(FULL_STATUS))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_inertia()
        .equals("cdr.state", "up")
        .equals("cdr.sandbox.open", Option::<usize>::None);
}

#[tokio::test]
async fn a_production_cdr_raises_no_band_and_is_not_asked_for_its_full_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/status"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("status-production.json").expect("a fixture"),
            "application/json",
        ))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(FULL_STATUS))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for page in ["/", "/help"] {
        let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
        answer.assert_ok();
        answer
            .assert_inertia()
            .equals("cdr.state", "up")
            .equals("cdr.sandbox", Option::<u8>::None);
    }
}

/// How often `viewer` asked the CDR for its full status.
async fn asked(viewer: &Viewer) -> usize {
    viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests")
        .iter()
        .filter(|request| request.url.path() == FULL_STATUS)
        .count()
}

#[tokio::test]
async fn a_full_status_that_is_off_is_asked_once_for_every_session() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    for _ in 0..2 {
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        for page in ["/", "/help", "/preferences"] {
            let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
            answer.assert_ok();
            answer
                .assert_inertia()
                .equals("cdr.sandbox.open", Option::<usize>::None);
        }
    }
    assert_eq!(1, asked(&viewer).await);
}

#[tokio::test]
async fn a_count_is_read_once_for_a_session() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    serve_full_status(&viewer).await;
    for page in ["/", "/help", "/preferences"] {
        let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
        answer.assert_inertia().equals("cdr.sandbox.open", 2);
    }
    assert_eq!(1, asked(&viewer).await);
}
