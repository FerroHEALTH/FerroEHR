// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Help names the manufacturer and states this build and the CDR's release,
//! read from its public status document, and every signed-in page names the
//! manufacturer.

use ferrohealth_config::units::Duration;
use laravel::testing::MakesHttpRequests as _;

use crate::support::{SESSION_COOKIE, Viewer};

#[tokio::test]
async fn help_states_the_cdrs_release() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Help")
        .equals("server.state", "read")
        .equals("server.value.version", "6.0.0")
        .equals("server.value.restApi", "1.1.0");
}

#[tokio::test]
async fn help_draws_an_unreachable_cdr_as_its_failure() {
    let viewer = Viewer::unreachable().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("server.state", "failed")
        .equals("server.failure.kind", "unreachable");
}

#[tokio::test]
async fn help_draws_a_cdr_that_never_answers_as_unreachable() {
    let viewer = Viewer::unanswered(Duration::from_millis(50))
        .await
        .expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("server.state", "failed")
        .equals("server.failure.kind", "unreachable");
}

#[tokio::test]
async fn help_names_the_manufacturer_with_its_address() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("manufacturer.name", "Cadasto B.V.")
        .equals(
            "manufacturer.postal_address",
            "Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands",
        )
        .equals("manufacturer.email", "info@cadasto.com");
}

#[tokio::test]
async fn every_signed_in_page_names_the_manufacturer() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    for at in ["/", "/patients", "/preferences", "/help"] {
        let page = viewer.app.get(at).cookie(SESSION_COOKIE, &session).await;
        page.assert_ok();
        page.assert_inertia()
            .equals("product.manufacturer", "Cadasto B.V.");
    }
}
