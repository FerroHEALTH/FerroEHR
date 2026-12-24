// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list over a `wiremock` CDR: a page and a search go to the
//! CDR's patient list in a `POST` body with the user's own credential, a
//! search term never reaches a request line, and a reveal reads the EHR's
//! status.

use std::collections::BTreeMap;

use app::cdr::patients::PatientQuery;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, body_partial_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR serves its patient list.
const LIST: &str = "/ferroehr/rest/extensions/v1/admin/patient-list";

/// Answers the patient list's `body` with the invented page.
async fn serves(viewer: &Viewer, body: PatientQuery) {
    Mock::given(method("POST"))
        .and(path(LIST))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("patients.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_patient_list_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/patients")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_list_reads_a_page_of_the_cdr_with_the_users_token() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves(
        &viewer,
        PatientQuery {
            offset: 50,
            limit: 50,
            ..PatientQuery::default()
        },
    )
    .await;
    let page = viewer
        .app
        .get("/patients?page=1&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Patients")
        .equals("patients.search", "")
        .equals("patients.listing.state", "read")
        .equals("patients.listing.value.total", 5)
        .equals("patients.listing.value.index", 1)
        .equals("patients.listing.value.size", 50)
        .has_count("patients.listing.value.rows", 5)
        .equals("patients.listing.value.rows.0.name", "Jordan Sample")
        .equals("patients.listing.value.rows.0.birthDate", "1980-01-01")
        .equals("patients.listing.value.rows.0.subjectLast", "4821")
        .equals("patients.listing.value.rows.3.queryable", false);
}

#[tokio::test]
async fn a_search_term_is_sent_in_the_body_as_what_the_cdr_searches_by() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves(
        &viewer,
        PatientQuery {
            name: Some("jordan".to_owned()),
            birth_date: Some("1980-01-01".to_owned()),
            limit: 25,
            ..PatientQuery::default()
        },
    )
    .await;
    let page = viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", " jordan 01-01-1980 ")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Patients")
        .equals("patients.search", "jordan 01-01-1980")
        .equals("patients.listing.state", "read");
    for request in viewer.cdr.received_requests().await.unwrap_or_default() {
        assert!(
            !request.url.as_str().contains("jordan") && !request.url.as_str().contains("1980"),
            "a search term reached a request line"
        );
    }
}

#[tokio::test]
async fn a_search_the_cdr_finds_too_broad_is_drawn_as_its_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", "a")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("patients.unsearchable", false)
        .equals("patients.listing.state", "failed")
        .equals("patients.listing.failure.status", 400);
}

/// A CDR whose configuration does not say where a name is refuses the search
/// under a problem type of its own, which is no search that matched nobody.
#[tokio::test]
async fn a_search_the_cdr_has_no_path_for_is_told_apart() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(400).set_body_raw(
            r#"{"type":"https://example.org/problems/search-unmapped","title":"The deployment maps no path for this search","status":400}"#,
            "application/problem+json",
        ))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", "jordan")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("patients.unsearchable", true)
        .equals("patients.listing.failure.status", 400);
}

#[tokio::test]
async fn a_reveal_reads_the_whole_subject_id_from_the_ehr_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let ehr = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{ehr}/ehr_status"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-status.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/patients/{ehr}/subject"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("subject", "SYN-000-4821");
}

#[tokio::test]
async fn a_refused_reveal_answers_no_subject_and_the_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let ehr = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{ehr}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/patients/{ehr}/subject"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("subject", Option::<String>::None);
    answer.assert_json_path("failure.status", 403);
}

#[tokio::test]
async fn the_filters_travel_in_the_body_to_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(LIST))
        .and(body_partial_json(Kept {
            needs_attention: true,
            compositions_over: 100,
            not_archived: true,
            limit: 25,
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("patients.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/patients")
        .json(Filtered {
            q: "",
            attention: true,
            recent: true,
            large: true,
            unarchived: true,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("patients.narrowing.attention", true)
        .equals("patients.narrowing.recent", true)
        .equals("patients.narrowing.unarchived", true)
        .equals("patients.listing.state", "read");
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent: Since = received
        .iter()
        .find(|request| request.url.path() == LIST)
        .map(|request| serde_json::from_slice(&request.body).expect("a JSON body"))
        .expect("the list was read");
    assert!(
        sent.committed_since.is_some(),
        "a recent commit is asked for"
    );
}

/// The filters a search posts.
#[derive(serde::Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a filter of the page, on or off"
)]
struct Filtered<'a> {
    q: &'a str,
    attention: bool,
    recent: bool,
    large: bool,
    unarchived: bool,
}

/// The members of the CDR's body a filtered page holds beside the instant.
#[derive(serde::Serialize)]
struct Kept {
    needs_attention: bool,
    compositions_over: u64,
    not_archived: bool,
    limit: u16,
}

/// The instant a filtered page asks the CDR for.
#[derive(serde::Deserialize)]
struct Since {
    committed_since: Option<String>,
}
