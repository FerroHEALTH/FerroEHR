// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One audit record over a `wiremock` CDR: the FHIR R4 `read` of its
//! `AuditEvent` (`GET fhir/r4/AuditEvent/{id}`), its patient read from the
//! patient list, and its stored document with the patient's identifier
//! masked.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, carried, fixture};

/// Where the CDR serves the record of the fixture.
const AUDIT_EVENT: &str = "/ferroehr/rest/fhir/r4/AuditEvent/access-log-4711";

/// The patient list.
const PATIENT_LIST: &str = "/ferroehr/rest/extensions/v1/admin/patient-list";

/// The part of a patient list search the stub matches on.
#[derive(serde::Serialize)]
struct Asked {
    subject_id: &'static str,
    subject_namespace: &'static str,
}

/// Answers the read of the record with `answer`.
async fn serve_record(viewer: &Viewer, answer: ResponseTemplate) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENT))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("accept", "application/fhir+json"))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// The record of the fixture as the CDR answers it.
fn document() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(
        fixture("audit-event.json").expect("a fixture"),
        "application/fhir+json",
    )
}

#[tokio::test]
async fn a_record_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/audit/access-log-4711")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_record_draws_its_event_its_agents_and_its_objects() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_record(&viewer, document()).await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(Asked {
            subject_id: "SYN-000-4821",
            subject_namespace: "example.mrn",
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/audit/access-log-4711")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Audit/Record")
        .equals("record.state", "read")
        .equals("record.value.recorded", "2026-12-18T09:42:07.204Z")
        .equals("record.value.event", "Restful Operation")
        .equals("record.value.operation", "composition_get")
        .equals("record.value.action", "R")
        .equals("record.value.outcome", "0")
        .equals("record.value.source", "cdr.example.org")
        .equals("record.value.requestId", "req-6d02b7e1")
        .has_count("record.value.participants", 3)
        .equals("record.value.participants.0.role", "Destination Role ID")
        .equals("record.value.participants.0.network", "192.0.2.17")
        .equals("record.value.participants.2.requestor", true)
        .equals(
            "record.value.participants.2.name",
            "maximiliane.vandenbergh-oosterhuis@regional-hospital-group.example",
        )
        .equals("record.value.subject.state", "known")
        .equals("record.value.subject.person.name", "Jordan Sample")
        .equals("record.value.subject.person.subjectLast", "4821")
        .equals("record.value.ehrId", "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821")
        .has_count("record.value.objects", 1)
        .equals("record.value.objects.0.kind", "Domain Resource")
        .equals(
            "record.value.objects.0.id",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1",
        );
    let answer = carried(&page);
    assert!(
        !answer.contains("SYN-000-4821"),
        "the patient's identifier never reaches the page"
    );
    assert!(answer.contains("****"), "the document masks it");
}

/// Draws the record of the fixture with the namespace of its patient written
/// as `entity` says, over a patient list that holds the subject id in the
/// namespace `north.patients` alone.
async fn record_of(viewer: &Viewer, entity: &str) -> laravel::testing::TestResponse {
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let document = fixture("audit-event.json").expect("a fixture");
    let written = r#""what": { "identifier": { "value": "SYN-000-4821" } }, "detail": [{ "type": "namespace", "valueString": "example.mrn" }]"#;
    assert!(document.contains(written), "the fixture names its patient");
    serve_record(
        viewer,
        ResponseTemplate::new(200)
            .set_body_raw(document.replace(written, entity), "application/fhir+json"),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(Asked {
            subject_id: "SYN-000-4821",
            subject_namespace: "north.patients",
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/audit/access-log-4711")
        .cookie(SESSION_COOKIE, &session)
        .await
}

#[tokio::test]
async fn a_namespace_that_is_no_uri_is_read_from_the_entitys_detail() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = record_of(
        &viewer,
        r#""what": { "identifier": { "value": "SYN-000-4821" } },
           "detail": [{ "type": "namespace", "valueString": "north.patients" }]"#,
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("record.value.subject.state", "known")
        .equals("record.value.ehrId", "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821");
}

#[tokio::test]
async fn an_id_another_namespace_issued_names_nobody_and_links_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = record_of(
        &viewer,
        r#""what": { "identifier": { "system": "urn:oid:2.999.7.2", "value": "SYN-000-4821" } }"#,
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("record.value.subject.state", "unlisted")
        .equals("record.value.subject.subjectLast", "4821")
        .equals("record.value.ehrId", ());
    let answer = carried(&page);
    assert!(!answer.contains("Jordan Sample"), "the other patient");
    assert!(!answer.contains("SYN-000-4821"), "the identifier");
}

#[tokio::test]
async fn an_id_without_its_namespace_names_nobody() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = record_of(
        &viewer,
        r#""what": { "identifier": { "value": "SYN-000-4821" } }"#,
    )
    .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("record.value.subject.state", "unplaced")
        .equals("record.value.subject.subjectLast", "4821")
        .equals("record.value.ehrId", ());
}

#[tokio::test]
async fn an_id_no_record_carries_is_the_not_found_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_record(&viewer, ResponseTemplate::new(404)).await;
    for address in ["/audit/access-log-4711", "/audit/no%20id"] {
        viewer
            .app
            .get(address)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
}

#[tokio::test]
async fn a_record_the_cdr_refuses_is_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_record(&viewer, ResponseTemplate::new(403)).await;
    viewer
        .app
        .get("/audit/access-log-4711")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_record_the_cdr_cannot_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_record(&viewer, ResponseTemplate::new(503)).await;
    let page = viewer
        .app
        .get("/audit/access-log-4711")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("record.state", "failed")
        .equals("record.failure.status", 503);
}
