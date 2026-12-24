// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the viewer does for a user who is no administrator, by what the CDR
//! says they reach (`GET {extensions}access/reach`): an EHR id opens its
//! record, the patient list is not asked for, and a refused status or care
//! page names its reason and what the user may answer. What a page leaves out
//! rests on the role, never on the record (Regulation (EU) 2025/327, EHDS,
//! Art. 8). No specification governs the pages: our own design.

use std::collections::BTreeMap;
use std::error::Error;

use http::StatusCode;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, refusal};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// A viewer whose CDR answers that the user is an administrator or not, and
/// the session of the user signed in to it.
async fn viewer(administrator: bool) -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    let body = format!(
        r#"{{"records":true,"administrator":{administrator},"access_log":{administrator},"parties":true,"definitions":true,"barred_templates":["Example medication list.v1"]}}"#
    );
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/access/reach"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

/// Holds the CDR to no read of the patient list.
async fn no_list(viewer: &Viewer) {
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .respond_with(ResponseTemplate::new(403))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
}

/// Answers the read of the record's status with `answer`.
async fn status(viewer: &Viewer, answer: impl wiremock::Respond + 'static) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn every_page_carries_what_the_user_reaches() {
    let (viewer, session) = viewer(false).await.expect("the user signs in");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("reach.administrator", false)
        .equals("reach.accessLog", false)
        .equals("reach.barredTemplates.0", "Example medication list.v1");
}

#[tokio::test]
async fn an_ehr_id_opens_its_record_for_a_user_without_the_list() {
    let (viewer, session) = viewer(false).await.expect("the user signs in");
    no_list(&viewer).await;
    viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", EHR)]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn a_name_searches_nothing_for_a_user_without_the_list() {
    let (viewer, session) = viewer(false).await.expect("the user signs in");
    no_list(&viewer).await;
    let page = viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", "Sample")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Patients")
        .equals("patients.listing.state", "failed")
        .equals("patients.listing.failure.kind", "forbidden");
}

#[tokio::test]
async fn a_refused_status_or_care_page_names_its_reason() {
    let (viewer, session) = viewer(false).await.expect("the user signs in");
    status(&viewer, refusal("refused-no-care-relationship")).await;
    viewer.serve_record().await.expect("the record's reads");
    for page in ["status", "care"] {
        let answer = viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{page}");
        answer
            .assert_inertia()
            .component("Record/Refused")
            .equals("refusal", "refused-no-care-relationship");
    }
}

/// A record that reads as absent answers as an unknown one does.
#[tokio::test]
async fn a_status_or_care_page_of_an_absent_record_is_not_found() {
    let (viewer, session) = viewer(false).await.expect("the user signs in");
    status(&viewer, ResponseTemplate::new(404)).await;
    viewer.serve_record().await.expect("the record's reads");
    for page in ["status", "care"] {
        let answer = viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{page}");
    }
}

#[tokio::test]
async fn an_administrator_opens_the_status_page_of_a_record_they_may_not_read() {
    let (viewer, session) = viewer(true).await.expect("the user signs in");
    status(&viewer, refusal("refused-no-care-relationship")).await;
    viewer.serve_record().await.expect("the record's reads");
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/status"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Status")
        .equals("status.failure.status", 403);
}
