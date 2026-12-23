// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype upload over a `wiremock` CDR: one ADL source posted as
//! `text/plain` to the CDR's own archetype route of its release.

use laravel::http::client::Attachment;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The Definition API's archetypes at the CDR.
const ARCHETYPES: &str = "/ferroehr/rest/extensions/v1/definition/archetype";

/// Uploads a small file of `adl` while the CDR answers `status`, and
/// asserts the refusal `expected`.
async fn refused(adl: &str, status: u16, expected: (&str, &str)) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{ARCHETYPES}/adl{adl}")))
        .respond_with(ResponseTemplate::new(status).set_body_raw("{}", "application/json"))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/archetypes/upload")
        .header("referer", "http://localhost/archetypes/upload")
        .form([("adl", adl)])
        .attach("file", Attachment::from_data("archetype", "a.adl"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[expected]);
}

#[tokio::test]
async fn the_upload_form_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/archetypes/upload")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_form_carries_the_ids_the_cdr_stores() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for adl in ["adl1.4", "adl2"] {
        Mock::given(method("GET"))
            .and(path(format!("{ARCHETYPES}/{adl}")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                fixture(&format!("archetypes-{adl}.json")).expect("a fixture"),
                "application/json",
            ))
            .mount(&viewer.cdr)
            .await;
    }
    let page = viewer
        .app
        .get("/archetypes/upload")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("ArchetypeUpload")
        .has_count("held.value", 4);
}

#[tokio::test]
async fn a_source_of_each_release_is_uploaded_as_text_and_opens_the_list() {
    for adl in ["1.4", "2"] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let source = fixture("archetype.adls").expect("a fixture");
        Mock::given(method("POST"))
            .and(path(format!("{ARCHETYPES}/adl{adl}")))
            .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
            .and(header("content-type", "text/plain"))
            .and(header("prefer", "return=representation"))
            .and(body_string(source.clone()))
            .respond_with(ResponseTemplate::new(201).set_body_raw(
                r#""openEHR-EHR-CLUSTER.anatomical_location.v1.0.0""#,
                "application/json",
            ))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        viewer
            .app
            .post("/archetypes/upload")
            .header("referer", "http://localhost/archetypes/upload")
            .form([("adl", adl)])
            .attach("file", Attachment::from_data(source, "location.adls"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_redirect_to("/archetypes?q=openEHR-EHR-CLUSTER.anatomical_location.v1.0.0");
    }
}

#[tokio::test]
async fn a_held_id_is_drawn_on_the_file() {
    refused("2", 409, ("file", "held")).await;
}

#[tokio::test]
async fn a_file_the_cdr_refuses_is_drawn_on_the_file() {
    refused("2", 400, ("file", "refused")).await;
    refused("1.4", 422, ("file", "refused")).await;
}

#[tokio::test]
async fn any_other_failure_comes_back_with_its_status() {
    refused("1.4", 403, ("cdr", "forbidden:403")).await;
}

#[tokio::test]
async fn a_refused_file_carries_what_the_cdr_said_with_three_violations_at_most() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let body = r#"{
        "type": "about:blank",
        "status": 422,
        "detail": "the content fails validation at 4 path(s)",
        "errors": [
            { "path": "/definition", "detail": "rule 1" },
            { "path": "/definition", "detail": "rule 2" },
            { "path": "/definition", "detail": "rule 3" },
            { "path": "/definition", "detail": "rule 4" }
        ]
    }"#;
    Mock::given(method("POST"))
        .and(path(format!("{ARCHETYPES}/adl2")))
        .respond_with(ResponseTemplate::new(422).set_body_raw(body, "application/problem+json"))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/archetypes/upload")
        .header("referer", "http://localhost/archetypes/upload")
        .form([("adl", "2")])
        .attach("file", Attachment::from_data("archetype", "a.adls"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[
            ("file", "refused"),
            (
                "reason",
                "rule 1\nrule 2\nrule 3\nthe content fails validation at 4 path(s)",
            ),
        ]);
}
