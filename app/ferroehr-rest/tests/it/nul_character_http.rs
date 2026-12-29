// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A request that holds the character `U+0000` is refused `400` at every door a
//! text enters by, and stores nothing.
//!
//! PostgreSQL stores the character in no text (PostgreSQL 18, "Character Types")
//! and XML 1.0 §2.2 cannot write it. No openEHR text speaks of it, so the refusal
//! is our own design, with the status ITS-REST overview
//! `Requests_and_responses.md` §HTTP status codes gives to what "is invalid".

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};

use crate::common::{create_ehr, full, send, test_router};

/// Sends `body` as `media` to `route` and returns its status and its answer.
async fn sent(
    app: &Router,
    (method, route): (&str, &str),
    media: &str,
    body: impl Into<Body>,
) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(full(route))
        .header(header::CONTENT_TYPE, media)
        .header("openehr-template-id", "any")
        .body(body.into())
        .expect("the request builds");
    let (status, _, text) = send(app, request).await;
    (status, text)
}

fn assert_refused(door: &str, (status, text): &(StatusCode, String)) {
    assert_eq!(*status, StatusCode::BAD_REQUEST, "{door}: {text}");
    assert!(
        text.contains("U+0000"),
        "{door} names the character: {text}"
    );
}

#[tokio::test]
async fn a_json_body_with_the_character_is_refused_on_every_route() {
    let (_db, app) = test_router().await;
    let ehr = create_ehr(&app).await;
    let json = "application/json";
    let named = r#"{"name":{"_type":"DV_TEXT","value":"a\u0000b"}}"#;
    for (method, route) in [
        ("POST", "/ehr".to_owned()),
        ("POST", format!("/ehr/{ehr}/composition")),
        ("POST", format!("/ehr/{ehr}/directory")),
        ("POST", format!("/ehr/{ehr}/contribution")),
        ("PUT", format!("/ehr/{ehr}/ehr_status")),
        ("POST", "/demographic/person".to_owned()),
        ("POST", "/demographic/contribution".to_owned()),
        ("POST", "/message/import".to_owned()),
        ("POST", "/query/aql".to_owned()),
        ("PUT", "/definition/query/org.example::nul/1.0.0".to_owned()),
    ] {
        let answer = sent(&app, (method, &route), json, named).await;
        assert_refused(
            &format!("{method} {}", route.replace(&ehr, "{ehr_id}")),
            &answer,
        );
    }
}

#[tokio::test]
async fn the_character_itself_is_refused_in_xml_and_in_plain_text() {
    let (_db, app) = test_router().await;
    let ehr = create_ehr(&app).await;
    let composition = format!("/ehr/{ehr}/composition");
    for (route, media, body) in [
        (
            ("POST", composition.as_str()),
            "application/xml",
            "<composition><name><value>a\0b</value></name></composition>",
        ),
        (
            ("POST", "/definition/template/adl1.4"),
            "application/xml",
            "<template><concept>a\0b</concept></template>",
        ),
        (
            ("PUT", "/definition/query/org.example::nul/1.0.0"),
            "text/plain",
            "SELECT e/ehr_id/value AS a\0b FROM EHR e",
        ),
    ] {
        assert_refused(media, &sent(&app, route, media, body).await);
    }
}

/// XML 1.0 §4.1 lets no reference stand for a character §2.2 does not admit.
#[tokio::test]
async fn a_reference_to_the_character_in_xml_is_refused() {
    let (_db, app) = test_router().await;
    let ehr = create_ehr(&app).await;
    let (status, text) = sent(
        &app,
        ("POST", &format!("/ehr/{ehr}/composition")),
        "application/xml",
        "<composition><name><value>a&#0;b</value></name></composition>",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
}

#[tokio::test]
async fn an_address_with_the_character_is_refused() {
    let (_db, app) = test_router().await;
    for address in [
        "/ehr?subject_id=a%00b&subject_namespace=n",
        "/query/aql?q=SELECT%20e%20FROM%20EHR%20e%20WHERE%20e/ehr_id/value=%27a%00b%27",
        "/definition/query/a%00b",
    ] {
        assert_refused(
            address,
            &sent(&app, ("GET", address), "text/plain", "").await,
        );
    }
}

/// Six plain characters that only look like the escape are a text like any other.
#[tokio::test]
async fn an_escaped_backslash_before_u0000_is_stored() {
    let (_db, app) = test_router().await;
    let answer = sent(
        &app,
        ("POST", "/query/aql"),
        "application/json",
        r#"{"q":"SELECT e/ehr_id/value FROM EHR e WHERE e/ehr_id/value = $id","query_parameters":{"id":"\\u0000"}}"#,
    )
    .await;
    assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
}

/// A request need not name its type (ITS-REST overview `Resources.md` §JSON Format),
/// and its body is then read in the format of the operation.
#[tokio::test]
async fn a_body_that_names_no_type_is_refused_too() {
    let (_db, app) = test_router().await;
    let ehr = create_ehr(&app).await;
    for (method, route, body) in [
        (
            "POST",
            format!("/ehr/{ehr}/composition"),
            r#"{"_type":"COMPOSITION","name":{"_type":"DV_TEXT","value":"a\u0000b"}}"#,
        ),
        (
            "PUT",
            "/definition/query/org.example::nul/1.0.0".to_owned(),
            "SELECT e/ehr_id/value AS a\0b FROM EHR e",
        ),
        (
            "POST",
            "/definition/template/adl2".to_owned(),
            "operational_template (adl_version=2.0.6)\n    a\0b\n",
        ),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(full(&route))
            .body(Body::from(body))
            .expect("the request builds");
        let (status, _, text) = send(&app, request).await;
        assert_refused(&route.replace(&ehr, "{ehr_id}"), &(status, text));
    }
}
