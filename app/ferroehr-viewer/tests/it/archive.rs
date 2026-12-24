// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract and its return from the CDR's archival
//! tier, and the move of a party to and from it.

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, serve_party};

/// The EHR every case names.
const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

/// The invented ward, a `GROUP`, every case moves.
const PARTY: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented physician, a `PERSON`.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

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

/// Every clinical list of an archived record would say that it holds nothing
/// (#8224), so the viewer has no way to archive one.
#[tokio::test]
async fn no_address_of_the_viewer_archives_a_record() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/archive/ehrs"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/patients/{EHR}/archive"))
        .form([("way", "archive")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    assert_eq!(answer.status(), http::StatusCode::NOT_FOUND);
}

/// Asks for the record back, which the CDR answers with `status`.
async fn restore(status: u16) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(
            "/ferroehr/rest/extensions/v1/admin/archive/ehrs/restore",
        ))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string(format!(r#"{{"ehr_ids":["{EHR}"]}}"#)))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/restore"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
}

#[tokio::test]
async fn a_restore_brings_the_ehr_back() {
    restore(204)
        .await
        .assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn a_restore_the_cdr_refuses_comes_back_with_its_status() {
    restore(403)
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
        .post(format!("/parties/{PARTY}/archive"))
        .header("referer", format!("http://localhost/parties/{PARTY}"))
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
    serve_party(&viewer, PARTY).await.expect("the CDR answers");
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

/// Asks for the archive of `uid` on `viewer`, whose CDR must see no write.
async fn archive_refused(viewer: &Viewer, uid: &str) -> TestResponse {
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/archive/parties"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/parties/{uid}/archive"))
        .header("referer", format!("http://localhost/parties/{uid}"))
        .form([("way", "archive")])
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// A patient whose person is archived is not found by name (#8224).
#[tokio::test]
async fn no_address_of_the_viewer_archives_a_person() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    serve_party(&viewer, PERSON).await.expect("the CDR answers");
    let answer = archive_refused(&viewer, PERSON).await;
    assert_eq!(answer.status(), http::StatusCode::NOT_FOUND);
}

/// A party whose class could not be read may be a person.
#[tokio::test]
async fn a_party_whose_read_fails_is_not_archived() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{PARTY}/version"
        )))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    archive_refused(&viewer, PARTY)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}
