// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition over a `wiremock` CDR: a version is its `ORIGINAL_VERSION`
//! beside the revision history, the versions page reads the version picked
//! and the one before it, and a document is read in the format its `Accept`
//! names (ITS-REST 1.1.0 EHR API).

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented versioned composition.
const OBJECT: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f";

/// The CDR's path of the version `number` of the invented composition.
fn version_path(number: u32) -> String {
    format!(
        "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/version/{OBJECT}::example.cdr::{number}"
    )
}

/// Mounts the reads beside a version: the record's header and queries, and
/// the revision history.
async fn serve_beside(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("revision-history.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record-compositions.json").expect("a fixture"),
            "application/json",
        ))
        .with_priority(10)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the version `number` of the invented composition.
async fn serve_version(viewer: &Viewer, number: u32) {
    Mock::given(method("GET"))
        .and(path(version_path(number)))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture(&format!("composition-version-{number}.json")).expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_composition_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_version_is_drawn_with_its_commit_and_its_canonical_json() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 2).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Composition")
        .equals("composition.state", "read")
        .equals("composition.value.name", "Vital signs")
        .equals("composition.value.number", 2)
        .equals("composition.value.commit.change", "modification")
        .equals("composition.value.commit.committer", "Sam Example")
        .equals("composition.value.lifecycle", "complete")
        .equals("composition.value.signed", false)
        .equals("revisions.value.0.number", 2)
        .equals("revisions.value.1.commit.committer", "Lee Sample")
        .has_count("nearby.value", 8);
}

#[tokio::test]
async fn a_path_that_names_no_version_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .get(format!("/patients/{EHR}/compositions/{OBJECT}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_version_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    Mock::given(method("GET"))
        .and(path(version_path(7)))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::7"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_version_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    Mock::given(method("GET"))
        .and(path(version_path(2)))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("composition.state", "failed")
        .equals("composition.failure.status", 403)
        .equals("revisions.state", "read");
}

#[tokio::test]
async fn the_versions_page_reads_the_version_picked_and_the_one_before() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 2).await;
    serve_version(&viewer, 1).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1/versions?version=2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Versions")
        .equals("uid", format!("{OBJECT}::example.cdr::1"))
        .equals("version.value.number", 2)
        .equals("previous.value.number", 1)
        .equals("previous.value.commit.change", "creation")
        .has_count("revisions.value", 2);
}

#[tokio::test]
async fn the_first_version_has_none_before_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 1).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1/versions"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("version.value.number", 1)
        .equals("previous", Option::<String>::None);
}

#[tokio::test]
async fn a_document_is_read_in_the_format_its_accept_names() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2"
        )))
        .and(header("accept", "application/openehr.wt.flat+json"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"vital_signs/pulse/rate|magnitude":104}"#,
            "application/openehr.wt.flat+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/document?format=flat"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("text", r#"{"vital_signs/pulse/rate|magnitude":104}"#);
}

#[tokio::test]
async fn a_document_the_cdr_refuses_answers_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(406))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/document?format=structured"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("failure.status", 406);
    answer.assert_json_path("failure.kind", "refused");
}

/// The CDR's access-delay register.
const ACCESS_DELAY: &str = "/ferroehr/rest/openehr/v1/admin/access-delay";

/// A hold as its dialog posts it.
#[derive(serde::Serialize)]
struct Posted<'a> {
    basis: &'a str,
    until: &'a str,
}

/// A hold as the CDR's register takes it.
#[derive(serde::Serialize)]
struct Held<'a> {
    ehr_id: &'a str,
    vo_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<&'a str>,
    note: &'a str,
}

/// Posts a hold of the invented version 1 from the composition's page.
async fn post_hold(
    viewer: &Viewer,
    session: &str,
    posted: &Posted<'_>,
) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1/hold"
        ))
        .header(
            "referer",
            format!("http://localhost/patients/{EHR}/compositions/{OBJECT}::example.cdr::1"),
        )
        .form(posted)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn a_hold_ends_when_its_last_day_ends_in_the_site_time_zone() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(ACCESS_DELAY))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(Held {
            ehr_id: EHR,
            vo_id: OBJECT,
            until: Some("2026-12-22T00:00:00Z"),
            note: "Result to be discussed in person",
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        basis: "  Result to be discussed in person ",
        until: "2026-12-21",
    };
    post_hold(&viewer, &session, &posted)
        .await
        .assert_redirect_to(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1"
        ));
}

#[tokio::test]
async fn a_hold_without_a_last_day_leaves_the_end_to_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(ACCESS_DELAY))
        .and(body_json(Held {
            ehr_id: EHR,
            vo_id: OBJECT,
            until: None,
            note: "Result to be discussed in person",
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        basis: "Result to be discussed in person",
        until: "",
    };
    post_hold(&viewer, &session, &posted)
        .await
        .assert_redirect_to(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1"
        ));
}

#[tokio::test]
async fn a_hold_without_a_basis_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(ACCESS_DELAY))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for basis in ["", "   "] {
        let posted = Posted { basis, until: "" };
        post_hold(&viewer, &session, &posted)
            .await
            .assert_invalid_messages(&[("basis", "basis")]);
    }
}

#[tokio::test]
async fn a_hold_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(ACCESS_DELAY))
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        basis: "Result to be discussed in person",
        until: "2027-03-01",
    };
    post_hold(&viewer, &session, &posted)
        .await
        .assert_invalid_messages(&[("cdr", "refused:400")]);
}
