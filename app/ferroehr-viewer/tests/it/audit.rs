// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail over a `wiremock` CDR: a page of the IHE ITI-81 search
//! (`GET fhir/r4/AuditEvent`) of a range of days, each patient read from the
//! patient list by its subject id in the search's body, so the identifier
//! the record holds never reaches the page.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{
    body_partial_json, body_string_contains, header, method, path, query_param,
};
use wiremock::{Mock, ResponseTemplate};

use crate::lines::Lines;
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

/// The patient a trail is narrowed to, as the page posts it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Narrowed {
    ehr_id: Option<&'static str>,
}

/// The EHR of the patient the cases choose.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The identifier that EHR names its patient by.
const IDENTIFIER: &str = "SYN-000-4821";

/// The part of a patient list search by record the stub matches on.
#[derive(serde::Serialize)]
struct AskedRecord {
    ehr_id: &'static str,
}

/// The part of a patient list search by subject id the stub matches on.
#[derive(serde::Serialize)]
struct AskedId {
    subject_id: &'static str,
}

/// Mounts the patients the patient list holds of the identifier in any
/// namespace, as `list`, before every other answer.
async fn serve_sharing(viewer: &Viewer, list: String) {
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(AskedId {
            subject_id: IDENTIFIER,
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(list, "application/json"))
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the trail of the one patient, which the CDR answers to a search by
/// `POST` alone, `calls` times.
async fn serve_narrowed(viewer: &Viewer, calls: u64) {
    Mock::given(method("POST"))
        .and(path(format!("{AUDIT_EVENTS}/_search")))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(body_string_contains(format!(
            "&patient.identifier=%7C{IDENTIFIER}&"
        )))
        .and(body_string_contains("outcome=4,8,12"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("audit-events.json").expect("a fixture"),
            "application/fhir+json",
        ))
        .expect(calls)
        .mount(&viewer.cdr)
        .await;
    serve_sharing(viewer, fixture("record.json").expect("a fixture")).await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(AskedRecord { ehr_id: EHR }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

/// Asserts that no address the viewer asked the CDR for holds the patient's
/// identifier.
async fn assert_no_address_names_the_patient(viewer: &Viewer) {
    let asked = viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests are kept");
    assert!(!asked.is_empty());
    for request in asked {
        assert!(!request.url.as_str().contains(IDENTIFIER));
    }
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
        .post("/audit/export?from=2026-12-17&to=2026-12-18&failures=true")
        .json(Narrowed { ehr_id: None })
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
        .post("/audit/export?from=2026-12-18")
        .json(Narrowed { ehr_id: None })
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
        .post("/audit/export?from=2026-12-18&action=R&principal=svc-lab-interface&page=3&size=50")
        .json(Narrowed { ehr_id: None })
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
        .post("/audit/export?from=2026-12-18")
        .json(Narrowed { ehr_id: None })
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
        .post("/audit/export?from=2026-12-18")
        .json(Narrowed { ehr_id: None })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn the_export_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .post("/audit/export")
        .json(Narrowed { ehr_id: None })
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_trail_of_one_patient_is_searched_in_the_body_with_the_other_filters() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    serve_narrowed(&viewer, 1).await;
    let page = viewer
        .app
        .post("/audit?from=2026-12-18&failures=true&page=1&size=25")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Audit/Trail")
        .equals("trail.patient.ehrId", EHR)
        .equals("trail.patient.naming", "named")
        .equals("trail.patient.subject.person.name", "Jordan Sample")
        .equals("trail.filters.page", 1)
        .equals("trail.filters.failures", true);
    assert!(
        !carried(&page).contains(IDENTIFIER),
        "the identifier never reaches the page"
    );
    assert_no_address_names_the_patient(&viewer).await;
}

#[tokio::test]
async fn the_export_of_one_patient_holds_the_same_search() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_narrowed(&viewer, 1).await;
    let file = viewer
        .app
        .post("/audit/export?from=2026-12-18&failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await;
    file.assert_ok();
    file.assert_header("cache-control", "no-store");
    file.assert_header(
        "content-disposition",
        "attachment; filename=\"audit-trail-2026-12-18-2026-12-18.json\"",
    );
    assert_no_address_names_the_patient(&viewer).await;
}

#[tokio::test]
async fn a_record_that_names_no_patient_has_no_trail_and_no_export() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_narrowed(&viewer, 0).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"_type":"EHR_STATUS","subject":{"_type":"PARTY_SELF"}}"#,
            "application/json",
        ))
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/audit?failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("trail.patient.naming", "nobody")
        .equals("trail.listing.value.total", 0);
    viewer
        .app
        .post("/audit/export?failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn an_identifier_of_a_namespace_that_is_a_uri_is_searched_with_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let status = fixture("ehr-status.json").expect("a fixture").replace(
        r#""namespace": "example.mrn""#,
        r#""namespace": "urn:oid:2.999.7.1""#,
    );
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(status, "application/json"))
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{AUDIT_EVENTS}/_search")))
        .and(body_string_contains(format!(
            "&patient.identifier=urn%3Aoid%3A2.999.7.1%7C{IDENTIFIER}&"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("audit-events.json").expect("a fixture"),
            "application/fhir+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/audit")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("trail.patient.naming", "named")
        .equals("trail.listing.state", "read");
}

#[tokio::test]
async fn an_identifier_two_patients_have_in_namespaces_no_search_tells_apart_finds_neither() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let other = r#"{"patients":[{"ehr_id":"0b1c2d3e-4f50-4617-8293-a4b5c6d7e8f9","time_created":"2026-12-01T09:00:00Z","is_queryable":true,"is_modifiable":true,"subject_id":"****4821","subject_namespace":"example.other","compositions":0}],"total":1}"#;
    serve_sharing(&viewer, other.to_owned()).await;
    serve_narrowed(&viewer, 0).await;
    viewer
        .app
        .post("/audit?failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("trail.patient.naming", "shared")
        .equals("trail.listing.value.total", 0);
    viewer
        .app
        .post("/audit/export?failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_search_the_cdr_refuses_for_one_patient_keeps_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{AUDIT_EVENTS}/_search")))
        .respond_with(ResponseTemplate::new(500))
        .mount(&viewer.cdr)
        .await;
    serve_narrowed(&viewer, 0).await;
    let page = viewer
        .app
        .post("/audit")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("trail.listing.state", "failed")
        .equals("trail.listing.failure.status", 500);
}

/// A term as the filter posts it.
#[derive(serde::Serialize)]
struct Term {
    term: &'static str,
}

#[tokio::test]
async fn the_filter_offers_patients_by_name_and_never_by_identifier() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    serve_sharing(&viewer, fixture("record.json").expect("a fixture")).await;
    let offered = viewer
        .app
        .post("/audit/patients")
        .form(&Term { term: IDENTIFIER })
        .cookie(SESSION_COOKIE, &session)
        .await;
    offered.assert_ok();
    let offered = offered.text();
    assert!(offered.contains("Jordan Sample"));
    assert!(offered.contains(EHR));
    assert!(!offered.contains(IDENTIFIER));
}

#[tokio::test]
async fn neither_the_patient_nor_the_term_reaches_a_log_line_or_a_span() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_trail(&viewer).await;
    serve_narrowed(&viewer, 1).await;
    let (lines, held) = Lines::listen();
    viewer
        .app
        .post("/audit?from=2026-12-18&failures=true")
        .json(Narrowed { ehr_id: Some(EHR) })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
    viewer
        .app
        .post("/audit/patients")
        .form(&Term { term: IDENTIFIER })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
    drop(held);
    let logged = lines.text();
    for told in [IDENTIFIER, "Jordan", "1980-01-01"] {
        assert!(!logged.contains(told), "the log tells {told}");
    }
}
