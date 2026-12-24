// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A value set's page over a `wiremock` CDR, which answers its own
//! terminology extension.
//!
//! No specification governs the page: our own design.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The value set of the openEHR terminology at the CDR.
const CATEGORY: &str =
    "/ferroehr/rest/extensions/v1/terminology/openehr/value_set/composition_category";

/// Mounts the value set and its answers to the codes `433` and `249`.
async fn serve(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    Mock::given(method("GET"))
        .and(path(CATEGORY))
        .and(query_param_is_missing("candidate_code"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(fixture("value-set.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    for (code, answer) in [("433", r#"{"valid":true}"#), ("249", r#"{"valid":false}"#)] {
        Mock::given(method("GET"))
            .and(path(format!("{CATEGORY}/validate")))
            .and(query_param("candidate_code", code))
            .respond_with(ResponseTemplate::new(200).set_body_raw(answer, "application/json"))
            .mount(&viewer.cdr)
            .await;
    }
    Ok(())
}

#[tokio::test]
async fn the_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/terminology/value-sets/composition_category")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_holds_the_codes_of_the_openehr_terminology() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/terminology/value-sets/composition_category")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("ValueSet")
        .equals("set.id", "composition_category")
        .equals("set.terminology", "openehr")
        .equals("set.codes.value.version", "3.1.0")
        .equals("set.codes.value.listing.total", 4)
        .equals("set.codes.value.listing.rows.1.code", "433")
        .equals("set.codes.value.listing.rows.1.display", "event")
        .equals("set.check", serde_json::Value::Null);
}

#[tokio::test]
async fn a_page_past_the_last_code_keeps_the_total() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/terminology/value-sets/composition_category?page=1")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("set.codes.value.listing.rows", 0)
        .equals("set.codes.value.listing.total", 4);
}

#[tokio::test]
async fn a_code_the_set_holds_and_one_it_does_not_are_told_apart() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    for (code, held) in [("433", true), ("249", false)] {
        let page = viewer
            .app
            .get(format!(
                "/terminology/value-sets/composition_category?code=%20{code}%20"
            ))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("set.check.code", code)
            .equals("set.check.held.value", held);
    }
}

#[tokio::test]
async fn a_canonical_url_and_a_code_system_reach_the_cdr_as_one_segment_each() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/extensions/v1/terminology/http:%2F%2Fexample.org%2Fcs/value_set/http:%2F%2Fexample.org%2Fvs",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"terminology_id":"http://example.org/vs","terminology_version":null,"terms":{"a":{"code":"a"}}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/terminology/value-sets/http%3A%2F%2Fexample.org%2Fvs?terminology=http%3A%2F%2Fexample.org%2Fcs")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("set.id", "http://example.org/vs")
        .equals("set.codes.value.listing.rows.0.code", "a")
        .equals(
            "set.codes.value.listing.rows.0.display",
            serde_json::Value::Null,
        );
}

#[tokio::test]
async fn a_refusal_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for status in [403_u16, 404, 500] {
        viewer.cdr.reset().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&viewer.cdr)
            .await;
        let page = viewer
            .app
            .get("/terminology/value-sets/composition_category?code=433")
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("set.codes.state", "failed")
            .equals("set.codes.failure.status", status)
            .equals("set.check.held.state", "failed")
            .equals("set.check.held.failure.status", status);
    }
}

#[tokio::test]
async fn a_set_named_by_a_url_is_read_from_the_terminology_server() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/extensions/v1/terminology/fhir/value_set/http:%2F%2Fexample.org%2Fvs",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"terminology_id":"http://example.org/vs","terminology_version":null,"terms":{"a":{"code":"a","text":"A","code_system":"http://example.org/cs"}}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/terminology/value-sets/http%3A%2F%2Fexample.org%2Fvs")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia().equals(
        "set.codes.value.listing.rows.0.system",
        "http://example.org/cs",
    );
}
