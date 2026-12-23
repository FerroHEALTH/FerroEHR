// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The retention page over a `wiremock` CDR: the register and the due list
//! (`GET extensions/v1/admin/retention/policy` and `/due`), each due EHR's
//! patient read from the patient list by its EHR id.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// The register.
const REGISTER: &str = "/ferroehr/rest/extensions/v1/admin/retention/policy";

/// The due list.
const DUE: &str = "/ferroehr/rest/extensions/v1/admin/retention/due";

/// The patient list.
const PATIENT_LIST: &str = "/ferroehr/rest/extensions/v1/admin/patient-list";

/// The part of a patient list search the stub matches on.
#[derive(serde::Serialize)]
struct Asked {
    ehr_id: &'static str,
}

/// Mounts the register and the due list: one due EHR listed, the other not.
async fn serve_retention(viewer: &Viewer) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-policy.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(DUE))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-due.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(PATIENT_LIST))
        .and(body_partial_json(Asked {
            ehr_id: "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821",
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
            ehr_id: "a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177",
        }))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn retention_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/retention")
        .await
        .assert_redirect_to(sign_in_to("/retention"));
}

#[tokio::test]
async fn the_page_lists_the_register_and_names_each_due_patient() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_retention(&viewer).await;
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Retention/Index")
        .equals("retention.rules.state", "read")
        .equals("retention.rules.value.0.jurisdiction", "NL")
        .equals("retention.rules.value.0.period", "20 years")
        .equals("retention.rules.value.1.anchor", "majority")
        .equals("retention.rules.value.2.category", "medical_images")
        .equals("retention.due.state", "read")
        .equals("retention.due.value.more", false)
        .equals("retention.due.value.rows.0.subject.state", "known")
        .equals(
            "retention.due.value.rows.0.subject.person.name",
            "Jordan Sample",
        )
        .equals("retention.due.value.rows.0.objectsDue", 214)
        .equals("retention.due.value.rows.1.subject.state", "unlisted")
        .equals("retention.due.value.rows.1.objectsHeld", 2);
}

#[tokio::test]
async fn a_register_the_cdr_refuses_is_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    for route in [REGISTER, DUE] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(403))
            .mount(&viewer.cdr)
            .await;
    }
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 403);
}

#[tokio::test]
async fn a_due_list_the_cdr_cannot_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-policy.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(DUE))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("retention.rules.state", "read")
        .equals("retention.due.state", "failed")
        .equals("retention.due.failure.status", 503);
}
