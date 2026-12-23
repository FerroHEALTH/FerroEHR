// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract, and the move of a record or a party
//! to and from the CDR's archival tier.

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer};

/// The EHR every case reads.
const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

/// The invented party every case moves.
const PARTY: &str = "1f00aa00-0000-4000-8000-000000000002";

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
async fn an_archive_moves_the_ehr_and_goes_back_to_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/archive/ehrs"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string(format!(r#"{{"ehr_ids":["{EHR}"]}}"#)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/archive"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .form([("way", "archive")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn a_restore_brings_the_ehr_back() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(
            "/ferroehr/rest/extensions/v1/admin/archive/ehrs/restore",
        ))
        .and(body_string(format!(r#"{{"ehr_ids":["{EHR}"]}}"#)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/archive"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .form([("way", "restore")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn an_archive_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/archive/ehrs"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/archive"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .form([("way", "archive")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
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

#[tokio::test]
async fn a_move_with_no_way_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/archive"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .form([("way", "elsewhere")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["way"]);
}

/// Moves the invented party by `way`, which the CDR answers at `served` with
/// `status`.
async fn move_party(way: &str, served: &str, status: u16) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("/ferroehr/rest/extensions/v1/{served}")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string(format!(r#"{{"party_ids":["{PARTY}"]}}"#)))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/parties/{PARTY}/archive"))
        .header("referer", format!("http://localhost/parties/{PARTY}"))
        .form([("way", way)])
        .cookie(SESSION_COOKIE, &session)
        .await
}

#[tokio::test]
async fn an_archive_moves_the_party_and_goes_back_to_it() {
    move_party("archive", "admin/archive/parties", 204)
        .await
        .assert_redirect_to(format!("/parties/{PARTY}"));
}

#[tokio::test]
async fn a_restore_brings_the_party_back() {
    move_party("restore", "admin/archive/parties/restore", 204)
        .await
        .assert_redirect_to(format!("/parties/{PARTY}"));
}

#[tokio::test]
async fn a_party_archive_the_cdr_refuses_comes_back_with_its_status() {
    move_party("archive", "admin/archive/parties", 404)
        .await
        .assert_invalid_messages(&[("cdr", "refused:404")]);
}
