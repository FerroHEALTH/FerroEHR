// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record over a `wiremock` CDR: its header is the EHR's row of the
//! patient list, each summary list is an AQL query with the EHR id as its
//! parameter, a list that fails is drawn as its failure beside the others,
//! and the delete is the Admin API's.

use std::collections::BTreeMap;

use app::cdr::patients::PatientQuery;
use app::cdr::record::PROBLEMS;
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, body_partial_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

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
        .assert_redirect_to("/sign-in");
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
            "summary.problems.value.0.title",
            "Community-acquired pneumonia",
        )
        .equals("summary.problems.value.0.details.0", "2026-12-16")
        .has_count("summary.problems.value.2.details", 0)
        .equals("summary.medication.value.0.details.1", "Oral")
        .has_count("summary.allergies.value", 2);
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
