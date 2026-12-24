// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail over a `wiremock` CDR: a page of the IHE ITI-81 search
//! (`GET fhir/r4/AuditEvent`) of a range of days, each patient read from the
//! patient list by its subject id in the search's body, so the identifier
//! the record holds never reaches the page.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, carried, fixture};

/// Where the CDR serves the ITI-81 search.
const AUDIT_EVENTS: &str = "/ferroehr/rest/fhir/r4/AuditEvent";

/// The patient list.
const PATIENT_LIST: &str = "/ferroehr/rest/extensions/v1/admin/patient-list";

/// The part of a patient list search the stub matches on.
#[derive(serde::Serialize)]
struct Asked {
    subject_id: &'static str,
    subject_namespace: &'static str,
}

/// Mounts the search and the patient list: one subject listed, the other not.
async fn serve_trail(viewer: &Viewer) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("accept", "application/fhir+json"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("audit-events.json").expect("a fixture"),
            "application/fhir+json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(Asked {
            subject_id: "SYN-000-4821",
            subject_namespace: "urn:oid:2.999.7.1",
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(Asked {
            subject_id: "SYN-000-9999",
            subject_namespace: "urn:oid:2.999.7.1",
        }))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_trail_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/audit")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_trail_names_each_patient_by_the_patient_list() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    let page = viewer
        .app
        .get("/audit?from=2026-12-18&to=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Audit/Trail")
        .equals("trail.filters.from", "2026-12-18")
        .equals("trail.filters.size", 25)
        .equals("trail.listing.state", "read")
        .equals("trail.listing.value.total", 3)
        .equals("trail.listing.value.rows.0.principal", "sam@acme.example")
        .equals("trail.listing.value.rows.0.operation", "ehr_status_update")
        .equals("trail.listing.value.rows.0.action", "U")
        .equals("trail.listing.value.rows.0.outcome", "0")
        .equals("trail.listing.value.rows.0.subject.state", "known")
        .equals(
            "trail.listing.value.rows.0.subject.person.name",
            "Jordan Sample",
        )
        .equals(
            "trail.listing.value.rows.0.subject.person.subjectLast",
            "4821",
        )
        .equals("trail.listing.value.rows.1.subject.state", "none")
        .equals("trail.listing.value.rows.2.principal", "casey@acme.example")
        .equals("trail.listing.value.rows.2.outcome", "4")
        .equals("trail.listing.value.rows.2.subject.state", "unlisted")
        .equals("trail.listing.value.rows.2.subject.subjectLast", "9999");
    let answer = carried(&page);
    for identifier in ["SYN-000-4821", "SYN-000-9999"] {
        assert!(
            !answer.contains(identifier),
            "the record's subject identifier never reaches the page"
        );
    }
}

#[tokio::test]
async fn the_filters_reach_the_search_as_its_parameters() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .and(query_param("outcome", "4,8,12"))
        .and(query_param("action", "R"))
        .and(query_param("_count", "50"))
        .and(query_param("_offset", "100"))
        .and(query_param("_total", "accurate"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"Bundle","type":"searchset","total":0}"#,
            "application/fhir+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/audit?from=2026-12-01&to=2026-12-18&failures=true&action=R&page=2&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("trail.listing.state", "read")
        .equals("trail.listing.value.total", 0);
}

#[tokio::test]
async fn a_principal_reaches_the_search_as_its_agent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .and(query_param("agent", "svc-lab-interface"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"Bundle","type":"searchset","total":0}"#,
            "application/fhir+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/audit?from=2026-12-18&principal=%20svc-lab-interface%20")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("trail.filters.principal", "svc-lab-interface")
        .equals("trail.listing.state", "read");
}

#[tokio::test]
async fn a_trail_the_cdr_refuses_is_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/audit")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 403);
}

#[tokio::test]
async fn a_trail_the_cdr_cannot_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/audit")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("trail.listing.state", "failed")
        .equals("trail.listing.failure.status", 503);
}

#[tokio::test]
async fn the_export_is_the_cdrs_bundle_unchanged_and_never_cached() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    let answer = viewer
        .app
        .get("/audit/export?from=2026-12-17&to=2026-12-18&failures=true")
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_header("content-type", "application/fhir+json");
    answer.assert_header(
        "content-disposition",
        "attachment; filename=\"audit-trail-2026-12-17-2026-12-18.json\"",
    );
    answer.assert_header("cache-control", "no-store");
    let sent = fixture("audit-events.json").expect("a fixture");
    assert_eq!(
        answer.text(),
        sent,
        "the download is the CDR's Bundle, byte for byte"
    );
}

#[tokio::test]
async fn the_export_adds_no_patient_name_or_birth_date() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    let answer = viewer
        .app
        .get("/audit/export?from=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    let body = answer.text();
    assert!(
        !body.contains("Jordan Sample"),
        "the export names no patient"
    );
    assert!(
        !body.contains("1980-01-01"),
        "the export carries no birth date"
    );
}

#[tokio::test]
async fn the_export_asks_for_the_trails_filters_from_the_first_record() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .and(query_param("action", "R"))
        .and(query_param("agent", "svc-lab-interface"))
        .and(query_param("_count", "1000"))
        .and(query_param("_offset", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"Bundle","type":"searchset","total":0}"#,
            "application/fhir+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/audit/export?from=2026-12-18&action=R&principal=svc-lab-interface&page=3&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
}

#[tokio::test]
async fn an_export_the_cdr_refuses_is_a_403() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/audit/export?from=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn an_export_the_cdr_cannot_read_answers_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(AUDIT_EVENTS))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/audit/export?from=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn the_export_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/audit/export")
        .await
        .assert_redirect_to("/sign-in");
}
