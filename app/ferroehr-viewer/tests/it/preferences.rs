// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The user's choices: the Preferences page, its save into the
//! preferences cookie, and the language the user menu switches.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;

use crate::support::{SESSION_COOKIE, Viewer, sign_in_to};

/// The cookie the viewer keeps the user's choices in.
const PREFERENCES_COOKIE: &str = "ferroehr_viewer_preferences";

#[tokio::test]
async fn the_preferences_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/preferences")
        .await
        .assert_redirect_to(sign_in_to("/preferences"));
}

#[tokio::test]
async fn a_saved_choice_is_kept_and_the_user_goes_back() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let saved = viewer
        .app
        .put("/preferences")
        .form(BTreeMap::from([
            ("language", "nl"),
            ("density", "compact"),
            ("dateFormat", "iso"),
            ("timeZone", "Europe/Amsterdam"),
            ("singleKeyShortcuts", "false"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    saved.assert_redirect();
    let kept = saved
        .cookie(PREFERENCES_COOKIE)
        .expect("a preferences cookie");
    assert!(kept.contains("\"density\":\"compact\""), "{kept}");
    let page = viewer
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .cookie(PREFERENCES_COOKIE, &kept)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Preferences")
        .equals("locale", "nl")
        .equals("preferences.dateFormat", "iso")
        .equals("preferences.timeZone", "Europe/Amsterdam");
}

#[tokio::test]
async fn a_time_zone_the_database_does_not_hold_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let saved = viewer
        .app
        .put("/preferences")
        .form(BTreeMap::from([
            ("language", "en"),
            ("density", "comfortable"),
            ("dateFormat", "medium"),
            ("timeZone", "Europe/Atlantis"),
            ("singleKeyShortcuts", "true"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    saved.assert_cookie_missing(PREFERENCES_COOKIE);
}

#[tokio::test]
async fn the_language_switch_keeps_the_language_alone() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let switched = viewer
        .app
        .put("/language")
        .form(BTreeMap::from([("locale", "nl")]))
        .await;
    switched.assert_redirect();
    let kept = switched
        .cookie(PREFERENCES_COOKIE)
        .expect("a preferences cookie");
    assert!(kept.contains("\"language\":\"nl\""), "{kept}");
}

#[tokio::test]
async fn a_language_the_viewer_does_not_ship_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .put("/language")
        .form(BTreeMap::from([("locale", "fr")]))
        .await
        .assert_cookie_missing(PREFERENCES_COOKIE);
}
