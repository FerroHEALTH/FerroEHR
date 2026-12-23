// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminology pages over a `wiremock` CDR, which answers its own
//! terminology extension: the look-up, the hierarchy with the subsumption
//! test, and the value set list.
//!
//! No specification governs the pages: our own design.

use laravel::testing::MakesHttpRequests as _;
use serde_json::Value;
use wiremock::matchers::{method, path, path_regex, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer};

/// The terminology extension at the CDR.
const TERMINOLOGY: &str = "/ferroehr/rest/extensions/v1/terminology";

/// An invented code system as it stands in the CDR's path.
const SYSTEM: &str = "http:%2F%2Fexample.org%2Fcs";

/// The same as a query parameter of the viewer.
const SYSTEM_QUERY: &str = "system=http%3A%2F%2Fexample.org%2Fcs";

/// A concept between one parent and one child.
const CONCEPT: &str = r#"{
    "terminology_id": "http://example.org/cs",
    "code": "b",
    "text": "Middle",
    "designations": [{ "language": "nl", "text": "midden" }],
    "parents": [{ "code": "a", "text": "Top" }],
    "children": [{ "code": "c" }]
}"#;

/// Answers a `GET` of `at` with `status` and `body`.
async fn answers(viewer: &Viewer, at: &str, status: u16, body: &str) {
    Mock::given(method("GET"))
        .and(path(format!("{TERMINOLOGY}/{at}")))
        .respond_with(ResponseTemplate::new(status).set_body_raw(body, "application/json"))
        .mount(&viewer.cdr)
        .await;
}

/// The signed-in page at `at` of `viewer`.
async fn page(viewer: &Viewer, at: &str) -> laravel::testing::TestResponse {
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer.app.get(at).cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page
}

#[tokio::test]
async fn the_pages_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for at in [
        "/terminology",
        "/terminology/hierarchy",
        "/terminology/value-sets",
    ] {
        viewer.app.get(at).await.assert_redirect_to("/sign-in");
    }
}

#[tokio::test]
async fn an_empty_look_up_asks_the_cdr_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = page(&viewer, "/terminology").await;
    page.assert_inertia()
        .component("Terminology")
        .equals("terminology.system", "openehr")
        .equals("terminology.matches", Value::Null)
        .equals("terminology.concept", Value::Null);
}

#[tokio::test]
async fn a_text_is_searched_a_page_at_a_time_and_is_no_code() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path(format!("{TERMINOLOGY}/{SYSTEM}/concept")))
        .and(query_param("filter", "mid"))
        .and(query_param("offset", "25"))
        .and(query_param("fetch", "25"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"terminology_id":"x","total":26,"offset":25,"concepts":[{"code":"b","text":"Middle","inactive":true}]}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    answers(&viewer, &format!("{SYSTEM}/concept/mid"), 404, "{}").await;
    let page = page(
        &viewer,
        &format!("/terminology?{SYSTEM_QUERY}&q=%20mid%20&page=1"),
    )
    .await;
    page.assert_inertia()
        .equals("terminology.term", "mid")
        .equals("terminology.matches.value.total", 26)
        .equals("terminology.matches.value.index", 1)
        .equals("terminology.matches.value.rows.0.code", "b")
        .equals("terminology.matches.value.rows.0.inactive", true)
        .equals("terminology.concept", Value::Null);
}

#[tokio::test]
async fn a_term_that_is_a_code_opens_its_concept() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    answers(
        &viewer,
        &format!("{SYSTEM}/concept"),
        200,
        r#"{"terminology_id":"x","offset":0,"concepts":[]}"#,
    )
    .await;
    answers(&viewer, &format!("{SYSTEM}/concept/b"), 200, CONCEPT).await;
    let page = page(&viewer, &format!("/terminology?{SYSTEM_QUERY}&q=b")).await;
    page.assert_inertia()
        .equals("terminology.matches.value.total", Value::Null)
        .equals("terminology.concept.value.text", "Middle")
        .equals("terminology.concept.value.designations.0.text", "midden")
        .equals("terminology.concept.value.parents.0.code", "a")
        .equals("terminology.concept.value.children.0.text", Value::Null);
}

#[tokio::test]
async fn a_refusal_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path_regex(format!("^{TERMINOLOGY}/")))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    page(&viewer, "/terminology?q=mid")
        .await
        .assert_inertia()
        .equals("terminology.matches.failure.status", 403)
        .equals("terminology.concept.failure.status", 403);
    page(&viewer, "/terminology/hierarchy?code=b&a=b&b=a")
        .await
        .assert_inertia()
        .equals("hierarchy.concept.failure.status", 403)
        .equals("hierarchy.test.relation.failure.status", 403);
    page(&viewer, "/terminology/value-sets")
        .await
        .assert_inertia()
        .equals("sets.listing.failure.status", 403);
}

#[tokio::test]
async fn two_codes_are_tested_in_both_directions() {
    for (a, b, expected) in [
        ("c", "a", "below"),
        ("a", "c", "above"),
        ("c", "d", "neither"),
        ("c", "c", "same"),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        Mock::given(method("GET"))
            .and(path(format!("{TERMINOLOGY}/{SYSTEM}/subsumes")))
            .and(query_param("ref_code", "a"))
            .and(query_param("candidate", "c"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(r#"{"subsumes":true}"#, "application/json"),
            )
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
        answers(
            &viewer,
            &format!("{SYSTEM}/subsumes"),
            200,
            r#"{"subsumes":false}"#,
        )
        .await;
        page(
            &viewer,
            &format!("/terminology/hierarchy?{SYSTEM_QUERY}&a={a}&b={b}"),
        )
        .await
        .assert_inertia()
        .equals("hierarchy.concept", Value::Null)
        .equals("hierarchy.test.relation.value", expected);
    }
}

#[tokio::test]
async fn the_value_sets_are_the_servers_with_the_number_of_their_codes() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path(format!("{TERMINOLOGY}/fhir/value_set")))
        .and(query_param("title", "sev"))
        .and(query_param("cursor", "next"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"total":12,"cursor":"after","value_sets":[
                {"value_set_id":"http://example.org/vs/1","title":"Severity","version":"2","status":"active"},
                {"value_set_id":"http://example.org/vs/2","status":"draft"}]}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    for (set, status, body) in [("1", 200, r#"{"count":4}"#), ("2", 500, "{}")] {
        answers(
            &viewer,
            &format!("fhir/value_set/http:%2F%2Fexample.org%2Fvs%2F{set}/count"),
            status,
            body,
        )
        .await;
    }
    page(&viewer, "/terminology/value-sets?title=sev&cursor=next")
        .await
        .assert_inertia()
        .component("ValueSets")
        .equals("sets.server", true)
        .equals("sets.later", true)
        .equals("sets.listing.value.total", 12)
        .equals("sets.listing.value.cursor", "after")
        .equals("sets.listing.value.rows.0.codes", 4)
        .equals("sets.listing.value.rows.1.title", Value::Null)
        .equals("sets.listing.value.rows.1.codes", Value::Null);
}

#[tokio::test]
async fn the_openehr_terminologys_own_sets_are_asked_for_by_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path(format!("{TERMINOLOGY}/openehr/value_set")))
        .and(query_param_is_missing("title"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"total":0,"value_sets":[]}"#, "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    page(&viewer, "/terminology/value-sets?from=openehr")
        .await
        .assert_inertia()
        .equals("sets.server", false)
        .equals("sets.later", false)
        .equals("sets.listing.value.cursor", Value::Null);
}
