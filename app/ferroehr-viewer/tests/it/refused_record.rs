// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record is never drawn as empty when it is not: a refused record is
//! drawn as its refusal, every query over one record names it, and a list
//! the limit cuts off says so.
//!
//! A CDR leaves out of a query what the user may not read, and out of a
//! query that names no EHR each one that is not queryable, both without a
//! word (ITS-REST 1.1.0 `docs/query/Request.md`; RM 1.2.0
//! `EHR_STATUS.is_queryable`).

use app::cdr::filed::ALLERGIES;
use app::cdr::record::MOST;
use http::StatusCode;
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, Respond, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture, refusal};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// A version of a composition of it.
const VERSION: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1";

/// Every page of a record that shows what is recorded in it.
fn pages() -> Vec<String> {
    let mut pages: Vec<String> = [
        "",
        "/problems",
        "/medication",
        "/results",
        "/compositions",
        "/compositions/new",
        "/contributions",
        "/directory",
        "/directory/edit",
        "/tags",
    ]
    .map(|page| format!("/patients/{EHR}{page}"))
    .to_vec();
    pages.extend(
        ["", "/versions", "/edit"]
            .map(|page| format!("/patients/{EHR}/compositions/{VERSION}{page}")),
    );
    pages
}

/// Answers the read of the record's status with `answer`.
async fn answer_ehr(viewer: &Viewer, answer: impl Respond + 'static) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// The ad hoc queries the CDR got, each with the EHR its header names.
async fn queries(viewer: &Viewer) -> Vec<(String, Option<String>)> {
    viewer
        .cdr
        .received_requests()
        .await
        .expect("the stub records its requests")
        .iter()
        .filter(|request| request.url.path().ends_with("/query/aql"))
        .map(|request| {
            (
                String::from_utf8_lossy(&request.body).into_owned(),
                request
                    .headers
                    .get("openehr-ehr-id")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned),
            )
        })
        .collect()
}

#[tokio::test]
async fn every_page_of_a_refused_record_is_its_refusal_and_reads_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer_ehr(&viewer, refusal("refused-no-care-relationship")).await;
    viewer.serve_record().await.expect("the record's reads");
    for page in pages() {
        let answer = viewer
            .app
            .get(page.clone())
            .cookie(SESSION_COOKIE, &session)
            .await;
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{page}");
        answer
            .assert_inertia()
            .component("Record/Refused")
            .equals("ehrId", EHR)
            .equals("refusal", "refused-no-care-relationship");
        assert!(
            !answer.text().contains("Jordan Sample"),
            "{page} shows the patient of a refused record"
        );
    }
    assert_eq!(
        queries(&viewer).await,
        [],
        "a refused record is not queried"
    );
}

#[tokio::test]
async fn the_compositions_a_filter_draws_are_refused_too() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer_ehr(&viewer, refusal("refused-purpose-missing")).await;
    let answer = viewer
        .app
        .post(format!("/patients/{EHR}/compositions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    answer
        .assert_inertia()
        .component("Record/Refused")
        .equals("refusal", "refused-purpose-missing");
}

/// The CDR answers the EHR of a record under a restriction of processing and
/// refuses its status with a problem type of its own (GDPR Art. 18;
/// `legal_marks_http.rs` of the CDR's own tests).
#[tokio::test]
async fn a_record_whose_processing_is_restricted_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!("/ferroehr/rest/openehr/v1/ehr/{EHR}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("ehr.json").expect("a fixture"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    answer_ehr(
        &viewer,
        ResponseTemplate::new(403).set_body_raw(
            r#"{"type":"https://example.org/problems/processing-restricted","title":"Processing of this record is restricted","status":403}"#,
            "application/problem+json",
        ),
    )
    .await;
    viewer.serve_record().await.expect("the record's reads");
    let answer = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    answer
        .assert_inertia()
        .component("Record/Refused")
        .equals("refusal", "processing-restricted");
    assert_eq!(queries(&viewer).await, []);
}

#[tokio::test]
async fn a_refusal_without_a_code_is_a_refusal() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer_ehr(&viewer, ResponseTemplate::new(403)).await;
    let answer = viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    answer
        .assert_inertia()
        .component("Record/Refused")
        .equals("refusal", Option::<String>::None);
}

#[tokio::test]
async fn a_record_the_cdr_cannot_speak_for_is_not_drawn() {
    for (answered, shown) in [
        (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        answer_ehr(&viewer, ResponseTemplate::new(answered)).await;
        viewer.serve_record().await.expect("the record's reads");
        let answer = viewer
            .app
            .get(format!("/patients/{EHR}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        assert_eq!(answer.status(), shown, "the CDR answered {answered}");
        assert_eq!(queries(&viewer).await, []);
    }
}

#[tokio::test]
async fn the_pages_the_cdr_decides_apart_are_not_held_back() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer_ehr(&viewer, refusal("refused-no-care-relationship")).await;
    viewer.serve_record().await.expect("the record's reads");
    for (page, component) in [
        ("care", "Record/Care"),
        ("legal-marks", "Record/LegalMarks"),
        ("access", "Record/Access"),
        ("access-log", "Record/AccessLog"),
        ("status", "Record/Status"),
    ] {
        viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .component(component);
    }
}

#[tokio::test]
async fn every_query_over_a_record_names_it_and_no_other_query_names_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    viewer.serve_record().await.expect("the record's reads");
    for page in pages().into_iter().chain([
        String::from("/"),
        String::from("/parties"),
        format!("/patients/{EHR}/legal-marks"),
    ]) {
        viewer.app.get(page).cookie(SESSION_COOKIE, &session).await;
    }
    let asked = queries(&viewer).await;
    let (record, population): (Vec<_>, Vec<_>) = asked
        .into_iter()
        .partition(|(body, _)| body.contains("ehr_id/value = $ehr_id"));
    assert!(record.len() > 20, "the record's pages query it");
    assert!(
        !population.is_empty(),
        "the dashboard queries the population"
    );
    for (body, named) in record {
        assert_eq!(named.as_deref(), Some(EHR), "{body}");
    }
    for (body, named) in population {
        assert_eq!(named, None, "{body}");
    }
}

/// A result set of `rows` allergies.
#[derive(Serialize)]
struct Allergies {
    q: &'static str,
    columns: Vec<()>,
    rows: Vec<(String, &'static str, Patient, String, String)>,
}

/// The subject of an entry that is about the patient (RM `PARTY_SELF`).
#[derive(Serialize)]
struct Patient {
    #[serde(rename = "_type")]
    class: &'static str,
}

/// The part of an ad hoc query's body a mock matches: its AQL.
#[derive(Serialize)]
struct Asked<'a> {
    q: &'a str,
}

#[tokio::test]
async fn a_list_the_limit_cuts_off_says_so_and_a_whole_one_does_not() {
    for (held, shown, cut) in [(MOST, MOST, false), (MOST + 1, MOST, true)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let rows = (0..held)
            .map(|index| {
                (
                    String::from(VERSION),
                    "532",
                    Patient {
                        class: "PARTY_SELF",
                    },
                    format!("Example substance {index}"),
                    String::from("Rash"),
                )
            })
            .collect();
        Mock::given(method("POST"))
            .and(path("/ferroehr/rest/openehr/v1/query/aql"))
            .and(body_partial_json(Asked { q: ALLERGIES }))
            .respond_with(ResponseTemplate::new(200).set_body_json(Allergies {
                q: "",
                columns: Vec::new(),
                rows,
            }))
            .mount(&viewer.cdr)
            .await;
        viewer.serve_record().await.expect("the record's reads");
        viewer
            .app
            .get(format!("/patients/{EHR}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .has_count("summary.allergies.value", shown)
            .equals("summary.cut.allergies", cut)
            .equals("summary.cut.problems", false);
    }
}
