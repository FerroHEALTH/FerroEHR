// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox band: a CDR whose public status document declares the
//! `sandbox` profile raises it on every signed-in page, with the count of
//! open production safeguards its full status document names where the user
//! may read it, and a CDR of any other profile raises none.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use app::cdr::standing::HELD;

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The public status document on the CDR.
const STATUS: &str = "/ferroehr/rest/status";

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
        .and(path(STATUS))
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

/// How many times the CDR was asked for `at`.
async fn asked(viewer: &Viewer, at: &str) -> usize {
    viewer
        .cdr
        .received_requests()
        .await
        .expect("the CDR records its requests")
        .iter()
        .filter(|request| request.url.path() == at)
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
    assert_eq!(1, asked(&viewer, FULL_STATUS).await);
}

#[tokio::test]
async fn the_pages_of_half_a_minute_ask_the_cdr_for_its_status_once() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    serve_full_status(&viewer).await;
    viewer.app.freeze_time();
    let before = asked(&viewer, STATUS).await;
    for page in ["/help", "/preferences", "/help"] {
        let answer = viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
        answer.assert_inertia().equals("cdr.sandbox.open", 2);
    }
    assert_eq!(asked(&viewer, STATUS).await - before, 1, "one public read");
    assert_eq!(asked(&viewer, FULL_STATUS).await, 1, "one full read");
    viewer.app.travel(HELD);
    viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
    assert_eq!(asked(&viewer, STATUS).await - before, 2, "read again");
    assert_eq!(asked(&viewer, FULL_STATUS).await, 2, "read again");
}

#[tokio::test]
async fn a_cdr_that_did_not_answer_is_asked_again_by_the_next_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let down = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .await;
    down.assert_inertia().equals("cdr.state", "down");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let up = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .await;
    up.assert_inertia().equals("cdr.state", "up");
}

#[tokio::test]
async fn a_page_whose_call_failed_asks_for_the_status_again() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.app.freeze_time();
    Mock::given(method("GET"))
        .and(path(STATUS))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("status-production.json").expect("a fixture"),
            "application/json",
        ))
        .up_to_n_times(1)
        .mount(&viewer.cdr)
        .await;
    let up = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .await;
    up.assert_inertia().equals("cdr.state", "up");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let failed = viewer
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await;
    failed.assert_inertia().equals("cdr.state", "down");
}
