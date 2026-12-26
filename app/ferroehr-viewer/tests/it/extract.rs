// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer};

/// The EHR every case names.
const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

#[tokio::test]
async fn the_export_answers_the_extract_the_cdr_serves() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/message/export/{EHR}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"_type":"EXTRACT"}"#))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!("/patients/{EHR}/extract"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("text", r#"{"_type":"EXTRACT"}"#);
}

#[tokio::test]
async fn an_export_the_cdr_refuses_answers_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/message/export/{EHR}"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!("/patients/{EHR}/extract"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("failure.status", 404);
    answer.assert_json_path("failure.kind", "refused");
}

#[tokio::test]
async fn the_export_sits_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let answer = viewer.app.get(format!("/patients/{EHR}/extract")).await;
    assert_ne!(
        answer.status(),
        http::StatusCode::OK,
        "no extract without a session"
    );
}
