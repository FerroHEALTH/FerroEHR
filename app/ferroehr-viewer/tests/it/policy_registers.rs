// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's audit category map and access delay over a `wiremock` CDR:
//! each register with its versions, and its replacement over the version it
//! was read as.

use std::error::Error;

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde::Serialize;
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture, role_refusal};

/// The access delay's route.
const DELAY: &str = "/ferroehr/rest/extensions/v1/admin/registers/access-delay";

/// The document the cases write.
const DOCUMENT: &str = r#"{"enabled":true,"categories":["Laboratory-Reports"],"max_delay":"48h"}"#;

/// A replacement as the page posts it.
#[derive(Serialize)]
struct Posted {
    version: &'static str,
    document: &'static str,
}

/// A signed-in viewer.
async fn signed_in() -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    Ok((viewer, session))
}

/// Opens `/access-policy/{register}`.
async fn open(viewer: &Viewer, session: &str, register: &str) -> TestResponse {
    viewer
        .app
        .get(format!("/access-policy/{register}"))
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Posts `document` over `version` of the access delay.
async fn replace(
    viewer: &Viewer,
    session: &str,
    version: &'static str,
    document: &'static str,
) -> TestResponse {
    viewer
        .app
        .put("/access-policy/access-delay")
        .header("referer", "http://localhost/access-policy/access-delay")
        .form(&Posted { version, document })
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn a_register_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/access-policy/access-delay")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn each_register_shows_its_versions_back_to_the_default() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    for register in ["audit-categories", "access-delay"] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/ferroehr/rest/extensions/v1/admin/registers/{register}/history"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                fixture(&format!("register-{register}.json")).expect("the fixture reads"),
                "application/json",
            ))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        let page = open(&viewer, &session, register).await;
        page.assert_ok();
        page.assert_inertia()
            .component("Access/PolicyRegister")
            .equals("register", register)
            .has_count("versions.value", 2)
            .equals("versions.value.0.version", 1)
            .equals("versions.value.0.committer", "Example administrator")
            .equals("versions.value.1.version", 0)
            .equals("versions.value.1.committed", serde_json::Value::Null);
    }
}

#[tokio::test]
async fn a_name_that_is_no_register_is_not_found() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    open(&viewer, &session, "anything").await.assert_not_found();
}

#[tokio::test]
async fn a_register_the_cdr_refuses_is_the_no_access_page() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!("{DELAY}/history")))
        .respond_with(role_refusal("ADMIN", r#"["CLINICIAN"]"#))
        .mount(&viewer.cdr)
        .await;
    let page = open(&viewer, &session, "access-delay").await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("needed.role", "ADMIN");
}

#[tokio::test]
async fn a_replacement_names_the_version_it_was_read_as() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .and(path(DELAY))
        .and(header("if-match", "\"1\""))
        .and(header("content-type", "application/json"))
        .and(body_string(DOCUMENT))
        .respond_with(ResponseTemplate::new(200).set_body_raw("{}", "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    replace(&viewer, &session, "1", DOCUMENT)
        .await
        .assert_redirect_to("/access-policy/access-delay");
}

#[tokio::test]
async fn a_refused_replacement_comes_back_in_the_words_of_the_cdr() {
    for (status, field) in [(400, "refused"), (412, "stale")] {
        let (viewer, session) = signed_in().await.expect("the user signs in");
        Mock::given(method("PUT"))
            .and(path(DELAY))
            .respond_with(ResponseTemplate::new(status).set_body_raw(
                format!(
                    r#"{{"type":"about:blank","title":"Refused","status":{status},"detail":"what the CDR says"}}"#
                ),
                "application/problem+json",
            ))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        replace(&viewer, &session, "1", DOCUMENT)
            .await
            .assert_invalid_messages(&[(field, "what the CDR says")]);
    }
}

#[tokio::test]
async fn a_replacement_without_the_admin_role_comes_back_with_its_status() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .and(path(DELAY))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    replace(&viewer, &session, "1", DOCUMENT)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_document_that_is_no_json_never_reaches_the_cdr() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .and(path(DELAY))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    replace(&viewer, &session, "1", r#"{"enabled": true"#)
        .await
        .assert_invalid_messages(&[("document", "json")]);
}
