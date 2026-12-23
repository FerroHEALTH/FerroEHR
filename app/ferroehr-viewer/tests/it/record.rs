// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record over a `wiremock` CDR: its header is the EHR's row of the
//! patient list, each summary list is an AQL query with the EHR id as its
//! parameter, a list that fails is drawn as its failure beside the others,
//! and the delete is the Admin API's.

use std::collections::BTreeMap;

use app::cdr::patients::PatientQuery;
use app::cdr::record::{PROBLEMS, VITALS};
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{
    body_json, body_partial_json, header, method, path, path_regex, query_param,
};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The part of an ad hoc query's body a mock matches: its AQL and the EHR
/// it reads.
#[derive(Serialize)]
struct RecordQuery<'a> {
    q: &'a str,
    query_parameters: BTreeMap<&'a str, &'a str>,
}

#[tokio::test]
async fn a_record_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .await
        .assert_redirect_to(sign_in_to(format!("/patients/{EHR}")));
}

#[tokio::test]
async fn the_summary_reads_the_header_and_each_list_of_the_ehr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(PatientQuery {
            ehr_id: Some(EHR.parse().expect("a uuid")),
            limit: 1,
            ..PatientQuery::default()
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(RecordQuery {
            q: PROBLEMS,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record-problems.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Summary")
        .equals("ehrId", EHR)
        .equals("record.state", "read")
        .equals("record.value.name", "Jordan Sample")
        .equals("record.value.subjectLast", "4821")
        .equals("summary.recent.state", "read")
        .has_count("summary.recent.value", 4)
        .equals("summary.recent.value.0.name", "Vital signs")
        .equals("summary.recent.value.3.composer", Option::<String>::None)
        .equals(
            "summary.problems.value.0.name",
            "Community-acquired pneumonia",
        )
        .equals("summary.problems.value.0.onset", "2026-12-16")
        .equals("summary.problems.value.0.code", "J18.9")
        .equals("summary.problems.value.0.resolved", Option::<String>::None)
        .equals("summary.problems.value.3.resolved", "2021-08")
        .equals(
            "summary.problems.value.7.terminology",
            Option::<String>::None,
        )
        .equals("summary.medication.value.0.route", "Oral")
        .equals("summary.medication.value.3.route", Option::<String>::None)
        .equals("summary.medication.value.4.stop", "2026-12-17T09:00:00Z")
        .has_count("summary.allergies.value", 2)
        .has_count("summary.vitals.value", 7)
        .equals("summary.vitals.value.0.vital", "bloodPressure")
        .equals("summary.vitals.value.0.value", "128")
        .equals("summary.vitals.value.0.second", "82")
        .equals("summary.vitals.value.0.status", Option::<String>::None)
        .equals("summary.vitals.value.2.value", "38.6")
        .equals("summary.vitals.value.2.status", "H")
        .equals("summary.vitals.value.5.value", "Alert")
        .equals("summary.vitals.value.6.vital", "news2")
        .equals("summary.vitals.value.6.value", "5");
}

#[tokio::test]
async fn a_record_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(r#"{"rows":[]}"#, "application/json"))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure_beside_the_others() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(RecordQuery {
            q: PROBLEMS,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("summary.problems.state", "failed")
        .equals("summary.problems.failure.status", 403)
        .equals("summary.medication.state", "read")
        .equals("record.state", "read");
}

#[tokio::test]
async fn a_delete_removes_the_ehr_through_the_admin_api() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(format!("/ferroehr/rest/openehr/v1/admin/ehr/{EHR}")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/patients/{EHR}"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/patients");
}

#[tokio::test]
async fn a_delete_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(405))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/patients/{EHR}"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:405")]);
}

#[tokio::test]
async fn the_problems_page_lists_every_problem_with_its_code_and_resolution() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/problems"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Problems")
        .equals("record.state", "read")
        .has_count("problems.value", 8)
        .equals("problems.value.1.name", "Type 2 diabetes mellitus")
        .equals("problems.value.1.terminology", "ICD-10")
        .equals("problems.value.1.severity", "Mild")
        .equals("problems.value.1.recorder", "Dr Kim Example")
        .equals("problems.value.6.resolved", "2004");
}

#[tokio::test]
async fn the_medication_page_lists_every_order_with_its_period() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/medication"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Medication")
        .has_count("orders.value", 5)
        .equals("orders.value.0.medication", "Amoxicillin 500 mg")
        .equals("orders.value.0.directions", "500 mg, 3 times a day")
        .equals("orders.value.0.start", "2026-12-16T09:00:00Z")
        .equals("orders.value.0.stop", Option::<String>::None)
        .equals("orders.value.4.prescriber", "Dr Pat Example");
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/problems"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("record.state", "read")
        .equals("problems.state", "failed")
        .equals("problems.failure.status", 403);
}

#[tokio::test]
async fn a_list_of_an_ehr_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}/medication"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn the_results_page_lists_every_analyte_with_its_range_and_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/results"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Results")
        .equals("record.state", "read")
        .has_count("results.value", 32)
        .equals("results.value.0.name", "C-reactive protein")
        .equals("results.value.0.value", "104")
        .equals("results.value.0.units", "mg/L")
        .equals("results.value.0.status", "H")
        .equals("results.value.0.low", "0")
        .equals("results.value.0.high", "10")
        .equals("results.value.0.time", "2026-12-18T09:50:00Z")
        .equals("results.value.0.laboratory", "City Lab")
        .equals("results.value.3.value", "4.1")
        .equals("results.value.3.status", Option::<String>::None);
}

#[tokio::test]
async fn a_vital_sign_the_cdr_refuses_fails_the_strip_beside_the_other_lists() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(RecordQuery {
            q: VITALS[1].1,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("summary.vitals.state", "failed")
        .equals("summary.vitals.failure.status", 403)
        .equals("summary.problems.state", "read");
}

#[tokio::test]
async fn a_vital_sign_the_record_holds_no_reading_of_is_left_out() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(RecordQuery {
            q: VITALS[6].1,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(r#"{"rows":[]}"#, "application/json"))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("summary.vitals.value", 6)
        .equals("summary.vitals.value.5.vital", "consciousness");
}

/// Answers the CDR's term read of the UCUM unit `code` with `symbol` as its
/// print symbol.
async fn serve_print_symbol(viewer: &Viewer, code: &str, symbol: &str) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/terminology/http:%2F%2Funitsofmeasure.org/term/{code}"
        )))
        .and(query_param("attribute", "printSymbol"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            format!(
                r#"{{"terminology_id":"http://unitsofmeasure.org","terms":{{"{code}":{{"code":"{code}","text":"{code}","attributes":{{"printSymbol":"{symbol}"}}}}}}}}"#
            ),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_vital_sign_unit_is_drawn_by_the_print_symbol_the_terminology_answers() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_print_symbol(&viewer, "Cel", "°C").await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("units.Cel", "°C")
        .has_count("units", 1);
}

#[tokio::test]
async fn a_unit_the_terminology_cannot_answer_keeps_its_code() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path_regex(r"/extensions/v1/terminology/.+/term/.+$"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/results"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("results.value.0.units", "mg/L")
        .has_count("units", 0);
}
