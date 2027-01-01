// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record over a `wiremock` CDR: its header says whom it is
//! about, each summary list is an AQL query with the EHR id as its
//! parameter, a list that fails is drawn as its failure beside the others,
//! and the delete is the Admin API's.

use std::collections::BTreeMap;

use app::cdr::drafts::DRAFTS;
use app::cdr::filed::{ALLERGIES, MEDICATION, PROBLEM_SECTIONS, PROBLEMS};
use app::cdr::record::{RECENT, RESULTS, VITALS};
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde::Serialize;
use wiremock::matchers::{
    body_partial_json, body_string_contains, header, method, path, path_regex, query_param,
};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, AQL, RECORDS, SESSION_COOKIE, STATUS, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The part of an ad hoc query's body a mock matches: its AQL and the EHR
/// it reads.
#[derive(Serialize)]
struct RecordQuery<'a> {
    q: &'a str,
    query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The compositions the query of the finished versions names.
#[derive(Serialize)]
struct Finished<'a> {
    query_parameters: BTreeMap<&'a str, &'a str>,
}

#[tokio::test]
async fn a_record_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_summary_reads_the_header_and_each_list_of_the_ehr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-status.json").expect("a fixture"),
            "application/json",
        ))
        // The gate in front of the page and the header of the record.
        .expect(2)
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
        .equals("summary.recent.value.0.composer.name", "Sam Example")
        .equals("summary.recent.value.0.composer.patient", false)
        .equals(
            "summary.recent.value.2.composer.name",
            Option::<String>::None,
        )
        .equals("summary.recent.value.2.composer.reference", "PERSON")
        .equals("summary.recent.value.2.start", Option::<String>::None)
        .equals("summary.recent.value.2.committed", "2026-12-18T08:20:00Z")
        .equals("summary.recent.value.3.composer.patient", true)
        .equals(
            "summary.problems.value.0.name",
            "Community-acquired pneumonia",
        )
        .equals("summary.problems.value.0.onset", "2026-12-16")
        .equals("summary.problems.value.0.code", "J18.9")
        .equals("summary.problems.value.0.resolved", Option::<String>::None)
        .equals("summary.problems.value.4.resolved", "2021-08")
        .equals(
            "summary.problems.value.8.terminology",
            Option::<String>::None,
        )
        .equals("summary.medication.value.0.route", "Oral")
        .equals("summary.medication.value.3.route", Option::<String>::None)
        .equals("summary.medication.value.4.stop", "2026-12-17T09:00:00Z")
        .has_count("summary.allergies.value", 3)
        .equals("summary.allergies.value.0.certainty", "confirmed")
        .equals("summary.allergies.value.1.title", "Amoxicillin")
        .equals("summary.allergies.value.1.certainty", "refuted")
        .equals(
            "summary.allergies.value.2.certainty",
            Option::<String>::None,
        )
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
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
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

/// An entry whose headings did not read could be one of the past, so its list
/// is not drawn as if it had none.
#[tokio::test]
async fn a_list_whose_sections_do_not_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(RecordQuery {
            q: PROBLEM_SECTIONS,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}/problems"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("problems.state", "failed")
        .equals("problems.failure.status", 503);
}

/// Answers the query `aql` over the record with `rows`, before its fixture.
async fn answer_rows(viewer: &Viewer, aql: &str, rows: &str) {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_partial_json(RecordQuery {
            q: aql,
            query_parameters: BTreeMap::from([("ehr_id", EHR)]),
        }))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(format!(r#"{{"rows":[{rows}]}}"#), "application/json"),
        )
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// A problem that came back after a dated remission is a current illness, and the
/// page keeps the date beside its state (`problem_diagnosis` `at0030`, "resolution or
/// remission").
#[tokio::test]
async fn a_stated_status_wins_over_a_date_of_remission() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let row = |name: &str, phase: &str, remission: &str| {
        format!(
            r#"["4d5e6f7a-3b4c-4d5e-9f0a-1b2c3d4e5f6a::example.cdr::1","532",{{"_type":"PARTY_SELF"}},
            "{name}",null,null,"2019",null,"Dr Kim Example","2021-08",
            null,null,null,null,null,null,null,{phase},null,{remission}]"#
        )
    };
    let rows = [
        row("Breast cancer", r#""at0097""#, "null"),
        row("Lymphoma", "null", r#""at0090""#),
        row("Fractured wrist", "null", "null"),
    ];
    answer_rows(&viewer, PROBLEMS, &rows.join(",")).await;
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}/problems"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("problems.value.0.standing", "relapsed")
        .equals("problems.value.0.resolved", "2021-08")
        .equals("problems.value.1.standing", "remission")
        .equals("problems.value.2.standing", "resolved");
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
        .has_count("problems.value", 9)
        .equals("problems.value.0.standing", "open")
        .equals("problems.value.1.standing", "active")
        .equals("problems.value.2.standing", "open")
        .equals(
            "problems.value.2.sections.0",
            "Current & Past Medical History",
        )
        .equals("problems.value.3.standing", "past")
        .equals("problems.value.4.standing", "resolved")
        .has_count("problems.value.4.sections", 0)
        .equals("problems.value.1.name", "Type 2 diabetes mellitus")
        .equals("problems.value.1.terminology", "ICD-10")
        .equals("problems.value.1.severity", "Mild")
        .equals("problems.value.1.recorder.name", "Dr Kim Example")
        .equals("problems.value.7.resolved", "2004");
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
        .equals("orders.value.4.prescriber.name", "Dr Pat Example");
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
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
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
            q: &VITALS[1].1,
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
            q: &VITALS[6].1,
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

/// Refuses the query of the records over the population. The CDR answers a
/// `PERSON` to whoever may use its Demographic API, a clinician too.
async fn refuse_the_list(viewer: &Viewer) {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(RECORDS))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// A clinician is no administrator: every page of a record they may read names
/// its patient, the ones an administrator opens too (#8277).
#[tokio::test]
async fn a_clinician_sees_whose_record_is_open() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    refuse_the_list(&viewer).await;
    viewer.serve_record().await.expect("the record's reads");
    for page in [
        "",
        "/problems",
        "/results",
        "/compositions",
        "/compositions/new",
        "/contributions",
        "/directory",
        "/tags",
        "/access",
        "/care",
        "/status",
    ] {
        let answer = viewer
            .app
            .get(format!("/patients/{EHR}{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        answer.assert_ok();
        answer
            .assert_inertia()
            .equals("record.state", "read")
            .equals("record.value.name", "Jordan Sample")
            .equals("record.value.birthDate", "1980-01-01")
            .equals("record.value.namespace", "example.mrn")
            .equals("record.value.subjectLast", "4821");
    }
}

/// The invented status, its subject `id` of `namespace`.
fn status_of(id: &str, namespace: &str) -> String {
    fixture("ehr-status.json")
        .expect("a fixture")
        .replace("SYN-000-4821", id)
        .replace("example.mrn", namespace)
}

/// The page draws the words for a subject without a name; the reference its
/// status holds goes with them.
#[tokio::test]
async fn a_subject_without_a_name_keeps_its_reference() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let status = status_of("SYN-000-3368", "example.pseudonym");
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(200).set_body_raw(status, "application/json"))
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
        .equals("record.value.name", Option::<String>::None)
        .equals("record.value.nameUnknown", Option::<String>::None)
        .equals("record.value.namespace", "example.pseudonym")
        .equals("record.value.subjectLast", "3368");
}

/// A person whose name is held and cannot be told keeps the reason: two
/// identities and no legal one, or a name in parts and no whole.
#[tokio::test]
async fn a_name_that_cannot_be_told_keeps_its_reason() {
    let person = |identities: &str| {
        format!(
            r#"{{"q":"","columns":[],"rows":[[{{"_type":"PERSON",
            "name":{{"_type":"DV_TEXT","value":"Patient"}},
            "archetype_node_id":"openEHR-DEMOGRAPHIC-PERSON.patient.v3",
            "uid":{{"_type":"OBJECT_VERSION_ID","value":"5e00dd00-0000-7000-8000-000000000001::synthetic.cdr::1"}},
            "identities":[{identities}],
            "details":{{"_type":"ITEM_TREE","name":{{"_type":"DV_TEXT","value":"Details"}},"archetype_node_id":"id2",
              "items":[{{"_type":"ELEMENT","name":{{"_type":"DV_TEXT","value":"Record subject"}},"archetype_node_id":"id36",
                "value":{{"_type":"DV_IDENTIFIER","issuer":"example.mrn","id":"SYN-000-4821"}}}}]}}}}]]}}"#
        )
    };
    let identity = |purpose: &str, node: &str, texts: &[&str]| {
        let items: Vec<String> = texts
            .iter()
            .map(|text| {
                format!(
                    r#"{{"_type":"ELEMENT","name":{{"_type":"DV_TEXT","value":"Name"}},"archetype_node_id":"{node}",
                    "value":{{"_type":"DV_TEXT","value":"{text}"}}}}"#
                )
            })
            .collect();
        format!(
            r#"{{"_type":"PARTY_IDENTITY","name":{{"_type":"DV_TEXT","value":"{purpose}"}},"archetype_node_id":"id6",
            "details":{{"_type":"ITEM_TREE","name":{{"_type":"DV_TEXT","value":"Structure"}},"archetype_node_id":"id7",
            "items":[{}]}}}}"#,
            items.join(",")
        )
    };
    for (reason, identities) in [
        (
            "several",
            format!(
                "{},{}",
                identity("Birth name", "id8", &["Jordan Example"]),
                identity("Stage name", "id8", &["Jordan Sample"])
            ),
        ),
        (
            "parts",
            identity("Legal name", "id9", &["Jordan", "Sample"]),
        ),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        viewer
            .serve_queried(&["SELECT p FROM PERSON p"], person(&identities))
            .await;
        viewer.serve_record().await.expect("the record's reads");
        let page = viewer
            .app
            .get(format!("/patients/{EHR}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("record.value.name", Option::<String>::None)
            .equals("record.value.nameUnknown", reason);
    }
}

/// A user the CDR shows no `PERSON` to opens the record under its reference.
#[tokio::test]
async fn a_record_stays_open_without_the_person() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("SELECT p FROM PERSON p"))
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
        .equals("record.state", "read")
        .equals("record.value.name", Option::<String>::None)
        .equals("record.value.subjectLast", "4821")
        .equals("record.value.archivedAt", Option::<String>::None)
        .equals("record.value.undoneMergeSince", Option::<String>::None)
        .equals("record.value.inDoubtSince", Option::<String>::None);
}

/// Since when the CDR says the invented record is archived.
const ARCHIVED: &str = "2026-12-20T08:30:00Z";

/// Since when the CDR says a merge of its patient is undone and waits.
const UNDONE: &str = "2026-12-21T10:15:00Z";

/// The day since when the CDR says that nobody knows whose another record is.
const IN_DOUBT: &str = "2026-12-31";

/// Serves the record as an archived one whose documents are partly another
/// patient's, to a user the CDR refuses the patient list, and opens its page
/// `page`.
async fn open_archived(page: &str) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    refuse_the_list(&viewer).await;
    let told = format!("archived={ARCHIVED}, undone-merge={UNDONE}, record-in-doubt={IN_DOUBT}");
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ferroehr-notices", told.as_str())
                .set_body_raw(
                    fixture("ehr-status.json").expect("a fixture"),
                    "application/json",
                ),
        )
        .with_priority(1)
        // The gate in front of the page, or the status page's own read, and the header.
        .expect(2)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}{page}"))
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// AQL answers nothing of archived content, so a clinician must not take an
/// archived record for an empty one (#8224), nor another patient's documents for
/// this one's (#8421).
#[tokio::test]
async fn what_holds_of_the_whole_record_is_said_on_every_page() {
    for page in [
        "",
        "/problems",
        "/medication",
        "/results",
        "/compositions",
        "/status",
    ] {
        let answer = open_archived(page).await;
        answer.assert_ok();
        answer
            .assert_inertia()
            .equals("record.state", "read")
            .equals("record.value.archivedAt", ARCHIVED)
            .equals("record.value.undoneMergeSince", UNDONE)
            .equals("record.value.inDoubtSince", IN_DOUBT);
    }
}

/// A record the CDR names to nobody opens its administration, which an
/// administrator reads by its EHR id, with a head that names nobody.
#[tokio::test]
async fn a_record_the_cdr_does_not_name_opens_its_administration() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/restriction"))
        .and(query_param("ehr_id", EHR))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"restrictions":[]}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    for page in ["access", "access/edit", "status", "care", "legal-marks"] {
        let answer = viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        answer.assert_ok();
        answer.assert_inertia().equals("record", ());
    }
}

/// The versioned object of a composition whose latest version is a draft.
const DRAFTED: &str = "2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e";

/// RM 1.2.0 common, "Version Lifecycle": an `incomplete` version may be partial
/// and is not reviewed, so each list says on its row that it is one.
#[tokio::test]
async fn every_list_of_a_record_marks_the_rows_of_a_draft() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let entry = |state: &str, cells: &str| {
        format!(r#"["{DRAFTED}::example.cdr::3","{state}",{{"_type":"PARTY_SELF"}},{cells}]"#)
    };
    let both = |cells: &str| format!("{},{}", entry("553", cells), entry("532", cells));
    for (aql, rows) in [
        (PROBLEMS, both(r#""Asthma""#)),
        (MEDICATION, both(r#""Amoxicillin 500 mg""#)),
        (ALLERGIES, both(r#""Latex""#)),
        (RESULTS, both(r#""Blood tests","Potassium",4.1"#)),
        (
            VITALS[1].1.as_str(),
            entry("553", r#""2026-12-18T10:42:00Z",104,"H","/min""#),
        ),
        (
            RECENT,
            format!(
                r#"["{DRAFTED}::example.cdr::3","801","Laboratory results"],
                ["{DRAFTED}::example.cdr::2","532","Laboratory results"]"#
            ),
        ),
    ] {
        answer_rows(&viewer, aql, &rows).await;
    }
    viewer.serve_record().await.expect("the record's reads");
    let summary = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    let summary = summary.assert_inertia();
    for list in ["problems", "medication", "allergies"] {
        summary
            .equals(&format!("summary.{list}.value.0.draft"), "incomplete")
            .equals(
                &format!("summary.{list}.value.1.draft"),
                Option::<String>::None,
            );
    }
    summary
        .equals("summary.recent.value.0.draft", "abandoned")
        .equals("summary.recent.value.1.draft", Option::<String>::None)
        .equals("summary.vitals.value.1.draft", "incomplete")
        .equals("summary.vitals.value.0.draft", Option::<String>::None);
    for (page, list) in [
        ("problems", "problems"),
        ("medication", "orders"),
        ("results", "results"),
    ] {
        viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .equals(&format!("{list}.value.0.draft"), "incomplete")
            .equals(&format!("{list}.value.1.draft"), Option::<String>::None);
    }
}

/// Version 2 of the allergy archetype calls `at0064` "Unconfirmed" where version
/// 1 says "Likely", keeps the manifestation in a cluster of its own and says
/// "Inactive" in `at0130` (`corpus/archetypes/ckm/adl14`,
/// `openEHR-EHR-EVALUATION.adverse_reaction_risk`).
#[tokio::test]
async fn an_allergy_is_read_as_its_version_of_the_archetype_defines_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let row = |substance: &str, status: &str, version: &str, reactions: [&str; 2], active: &str| {
        let [first, second] = reactions;
        format!(
            r#"["{DRAFTED}::example.cdr::1","532",{{"_type":"PARTY_SELF"}},"{substance}",{first},"{status}","Status",
            {second},"openEHR-EHR-EVALUATION.adverse_reaction_risk.{version}",{active}]"#
        )
    };
    let (rash, hives) = ([r#""Rash""#, "null"], ["null", r#""Hives""#]);
    let (active, inactive) = (r#""at0131""#, r#""at0132""#);
    let rows = [
        row("Latex", "at0064", "v1", rash, "null"),
        row("Latex", "at0064", "v2", hives, active),
        row("Kiwi", "at0065", "v2", hives, active),
        row("Peanut", "at0065", "v2", hives, inactive),
        row("Amoxicillin", "at0066", "v2", hives, inactive),
    ];
    answer_rows(&viewer, ALLERGIES, &rows.join(",")).await;
    viewer.serve_record().await.expect("the record's reads");
    let summary = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    let summary = summary.assert_inertia();
    for (index, (certainty, reaction)) in [
        ("likely", "Rash"),
        ("unconfirmed", "Hives"),
        ("confirmed", "Hives"),
        ("resolved", "Hives"),
        ("refuted", "Hives"),
    ]
    .into_iter()
    .enumerate()
    {
        let item = format!("summary.allergies.value.{index}");
        summary
            .equals(&format!("{item}.certainty"), certainty)
            .equals(&format!("{item}.details.0"), reaction)
            .has_count(&format!("{item}.details"), 1);
    }
}

/// A row without a state could be a draft, so its list is not drawn as finished.
#[tokio::test]
async fn a_list_whose_rows_name_no_state_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let row = format!(r#"["{DRAFTED}::example.cdr::3",null,{{"_type":"PARTY_SELF"}},"Latex"]"#);
    answer_rows(&viewer, ALLERGIES, &row).await;
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("summary.allergies.state", "failed");
}

/// A draft over a finished version takes its place in every list, so the
/// summary leads to both; a draft that was never finished hides nothing.
#[tokio::test]
async fn the_summary_leads_to_the_finished_version_beneath_a_draft() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let first = "3c4d5e6f-2a3b-4c5d-8e9f-0a1b2c3d4e5f";
    let never = "4d5e6f7a-3b4c-4d5e-9f0a-1b2c3d4e5f6a";
    let drafts = format!(
        r#"["{DRAFTED}::example.cdr::4","553","Laboratory results"],
        ["{first}::example.cdr::1","553","Nursing note"],
        ["{never}::example.cdr::2","801","Admission note"]"#
    );
    answer_rows(&viewer, DRAFTS, &drafts).await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("CONTAINS VERSIONED_OBJECT vo"))
        .and(body_partial_json(Finished {
            query_parameters: BTreeMap::from([
                ("ehr_id", EHR),
                ("object0", DRAFTED),
                ("object1", never),
            ]),
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            format!(r#"{{"rows":[["{DRAFTED}::example.cdr::2"],["{DRAFTED}::example.cdr::1"]]}}"#),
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
    page.assert_inertia()
        .has_count("summary.drafts.value", 1)
        .equals("summary.drafts.value.0.name", "Laboratory results")
        .equals("summary.drafts.value.0.draft", "incomplete")
        .equals(
            "summary.drafts.value.0.composition",
            format!("{DRAFTED}::example.cdr::4"),
        )
        .equals(
            "summary.drafts.value.0.finished",
            format!("{DRAFTED}::example.cdr::2"),
        )
        .equals("summary.drafts.value.0.number", 2)
        .equals("summary.moreDrafts", false);
}
