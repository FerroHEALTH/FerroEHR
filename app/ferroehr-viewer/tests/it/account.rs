// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sign-in with a CDR account: offered only where `[sign_in] basic` asks
//! for it, checked with the CDR before a session begins, and sent with HTTP
//! Basic (RFC 7617) on every call after.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{BASIC, PASSWORD, SESSION_COOKIE, Viewer, carried, fixture};

/// The form of the test account.
fn form(password: &str) -> BTreeMap<&str, &str> {
    BTreeMap::from([("username", "synthetic-user"), ("password", password)])
}

#[tokio::test]
async fn the_sign_in_page_offers_the_account_form_only_where_configured() {
    for basic in [false, true] {
        let viewer = Viewer::offering(basic).await.expect("the viewer starts");
        viewer
            .app
            .get("/sign-in")
            .await
            .assert_inertia()
            .equals("offer.basic", basic)
            .equals("offer.provider", true);
    }
}

#[tokio::test]
async fn the_login_of_a_viewer_without_a_provider_leads_to_the_account_form() {
    let viewer = Viewer::without_provider().await.expect("the viewer starts");
    let login = viewer.app.get("/login?return=%2Fparties").await;
    login.assert_status(303);
    login.assert_redirect_to("/sign-in");
    viewer
        .app
        .get("/sign-in")
        .await
        .assert_inertia()
        .equals("offer.basic", true)
        .equals("offer.provider", false);
}

#[tokio::test]
async fn a_launch_of_a_viewer_without_a_provider_is_stopped() {
    let viewer = Viewer::without_provider().await.expect("the viewer starts");
    let launch = viewer
        .app
        .get("/launch?iss=https%3A%2F%2Fcdr.example.org&launch=synthetic")
        .await;
    launch.assert_status(503);
    launch
        .assert_inertia()
        .component("Auth/Stopped")
        .equals("code", "not_configured");
}

#[tokio::test]
async fn an_account_form_the_viewer_does_not_offer_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .post("/sign-in")
        .form(form(PASSWORD))
        .await
        .assert_not_found();
}

#[tokio::test]
async fn an_account_the_cdr_accepts_is_signed_in_and_sent_with_basic() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .and(header("authorization", BASIC))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("templates-adl1.4.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let signed = viewer.app.post("/sign-in").form(form(PASSWORD)).await;
    signed.assert_redirect_to("/");
    let session = signed.cookie(SESSION_COOKIE).expect("a session cookie");
    assert!(
        !carried(&signed).contains(PASSWORD),
        "the password reached the browser"
    );
    let page = viewer.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Dashboard")
        .equals("user.via", "account")
        .equals("user.name", "synthetic-user")
        .equals("dashboard.templates.state", "read");
}

#[tokio::test]
async fn an_account_the_cdr_refuses_goes_back_with_the_account_error() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&viewer.cdr)
        .await;
    let refused = viewer
        .app
        .post("/sign-in")
        .header("referer", "http://localhost/sign-in")
        .form(form("synthetic-wrong-password"))
        .await;
    refused.assert_invalid_messages(&[("account", "account")]);
    assert!(
        refused.cookie(SESSION_COOKIE).is_none(),
        "a refused account began a session"
    );
}

/// RFC 9110 §15.5.4: a `403` is an answer about this account, so the page does not ask to
/// try again (#8749).
#[tokio::test]
async fn an_account_the_cdr_accepts_and_refuses_the_read_goes_back_with_the_forbidden_error() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let refused = viewer
        .app
        .post("/sign-in")
        .header("referer", "http://localhost/sign-in")
        .form(form(PASSWORD))
        .await;
    refused.assert_invalid_messages(&[("account", "forbidden")]);
    assert!(
        refused.cookie(SESSION_COOKIE).is_none(),
        "a refused account began a session"
    );
}

#[tokio::test]
async fn an_account_the_cdr_cannot_check_goes_back_with_the_unavailable_error() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let refused = viewer
        .app
        .post("/sign-in")
        .header("referer", "http://localhost/sign-in")
        .form(form(PASSWORD))
        .await;
    refused.assert_invalid_messages(&[("account", "unavailable")]);
}

#[tokio::test]
async fn an_empty_account_form_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let refused = viewer
        .app
        .post("/sign-in")
        .header("referer", "http://localhost/sign-in")
        .form(form(""))
        .await;
    refused.assert_invalid(&["password"]);
}

/// The mark every page gives the user `form` signs in as.
async fn mark(viewer: &Viewer, form: BTreeMap<&str, &str>) -> String {
    let signed = viewer.app.post("/sign-in").form(form).await;
    let session = signed.cookie(SESSION_COOKIE).expect("a session cookie");
    let page = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .prop("user.key")
        .and_then(|mark| mark.as_str())
        .expect("the user's mark")
        .to_owned()
}

#[tokio::test]
async fn every_copy_gives_a_user_one_mark_that_no_other_user_has() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let copy = Viewer::offering(true).await.expect("a second copy starts");
    copy.serve_fixtures().await.expect("the fixtures mount");
    let first = mark(&viewer, form(PASSWORD)).await;
    assert_eq!(first, mark(&viewer, form(PASSWORD)).await, "the same user");
    assert_eq!(first, mark(&copy, form(PASSWORD)).await, "another copy");
    let other = BTreeMap::from([("username", "synthetic-other"), ("password", PASSWORD)]);
    let other = mark(&viewer, other).await;
    assert_ne!(first, other, "another user has another");
    assert!(!first.contains("synthetic"), "the mark names nobody");
}
