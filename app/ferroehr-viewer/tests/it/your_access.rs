// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Your access: the session's scopes with their reading, no token, and no
//! call to the CDR of the page's own.

use laravel::testing::MakesHttpRequests as _;

use crate::support::{ACCESS, PASSWORD, REFRESH, SESSION_COOKIE, Viewer, carried};

#[tokio::test]
async fn your_access_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/your-access")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_reads_the_scopes_and_carries_no_token() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/your-access")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("YourAccess")
        .equals("scopes.0.scope", "openid")
        .equals("scopes.0.reading.kind", "identity")
        .equals("user.via", "provider");
    let shown = carried(&page);
    for secret in [ACCESS, REFRESH] {
        assert!(!shown.contains(secret), "a token reached the page");
    }
}

#[tokio::test]
async fn an_account_has_no_scopes_and_its_password_stays_out() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    let signed = viewer
        .app
        .post("/sign-in")
        .form(std::collections::BTreeMap::from([
            ("username", "synthetic-user"),
            ("password", PASSWORD),
        ]))
        .await;
    let session = signed.cookie(SESSION_COOKIE).expect("a session cookie");
    let page = viewer
        .app
        .get("/your-access")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("scopes", 0)
        .equals("user.via", "account");
    assert!(!carried(&page).contains(PASSWORD));
}
