// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Compositions tab of a template over a `wiremock` CDR: a page is an
//! AQL query with the template and every filter value as parameters, each
//! record's patient is read by its EHR id, and a read that fails
//! is drawn as its failure.

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde::Serialize;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{AQL, RECORDS, SESSION_COOKIE, Viewer, fixture};

/// The tab of the invented vital signs template.
const TAB: &str = "/templates/Example%20vital%20signs.v1/compositions";

/// The invented record of Jordan Sample.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// An invented record the clinician may not read.
const REFUSED: &str = "a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177";

/// A narrowing as the page posts it.
#[derive(Default, Serialize)]
struct Posted<'a> {
    q: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    days: Option<u16>,
    composer: &'a [&'a str],
    patient: bool,
}

/// Answers a query whose body holds every one of `parts` with `answer`.
async fn answers(viewer: &Viewer, parts: &[&str], answer: ResponseTemplate, times: u64) {
    parts
        .iter()
        .fold(Mock::given(method("POST")).and(path(AQL)), |mock, part| {
            mock.and(body_string_contains(*part))
        })
        .respond_with(answer)
        .expect(times..)
        .mount(&viewer.cdr)
        .await;
}

/// The JSON fixture `name` as an answer.
fn json(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// A signed-in viewer over the template lists.
async fn signed_in() -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the CDR answers");
    (viewer, session)
}

/// Serves the record of [`EHR`] as one of `total` a search finds, the
/// composers, a page of rows and the counts to every query.
async fn serve(viewer: &Viewer, total: u64) {
    let records = if total == 0 {
        String::from(r#"{"columns":[],"rows":[]}"#)
    } else {
        fixture("record.json").expect("a fixture")
    };
    viewer
        .serve_people(&[], records)
        .await
        .expect("the patients");
    viewer
        .serve_queried(
            &["SELECT COUNT(e/ehr_id/value)"],
            format!(r##"{{"columns":[{{"name":"#0"}}],"rows":[[{total}]]}}"##),
        )
        .await;
    answers(
        viewer,
        &["SELECT DISTINCT c/composer/name"],
        json("record-composers.json"),
        0,
    )
    .await;
    answers(
        viewer,
        &["SELECT e/ehr_id/value"],
        json("template-compositions.json"),
        0,
    )
    .await;
    answers(
        viewer,
        &["$template", "$from"],
        json("count-template-compositions-today.json"),
        0,
    )
    .await;
    answers(
        viewer,
        &["$template"],
        json("count-template-compositions.json"),
        0,
    )
    .await;
}

/// Posts `posted` to the tab.
async fn narrowed(viewer: &Viewer, session: &str, posted: &Posted<'_>) -> TestResponse {
    viewer
        .app
        .post(TAB)
        .json(posted)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_tab_lists_the_compositions_with_their_patients() {
    let (viewer, session) = signed_in().await;
    serve(&viewer, 1).await;
    let page = viewer.app.get(TAB).cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("TemplateCompositions")
        .equals("page.id", "Example vital signs.v1")
        .equals("page.listing.value.total", 41220)
        .equals("page.today", 2914)
        .has_count("page.listing.value.rows", 5)
        .equals("page.listing.value.rows.2.version", 2)
        .equals("page.listing.value.rows.2.draft", Option::<String>::None)
        .equals("page.listing.value.rows.3.draft", "incomplete")
        .equals("page.patients.value.0.name", "Jordan Sample")
        .equals("page.patients.value.0.subjectLast", "4821")
        .missing("page.patients.value.0.namespace");
}

/// A clinician is no administrator, so no query asks for the records, and they
/// see the name of each record they may read: one that refuses them takes no
/// other name away (#8277).
#[tokio::test]
async fn a_clinician_sees_the_patients_of_the_records_they_may_read() {
    let (viewer, session) = signed_in().await;
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/access/reach"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"records":true,"administrator":false,"access_log":false,"parties":false,"definitions":true,"barred_templates":[]}"#,
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(RECORDS))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{REFUSED}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_subject().await.expect("the CDR answers");
    serve(&viewer, 1).await;
    let page = viewer.app.get(TAB).cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("page.listing.value.rows", 5)
        .equals("page.patients.state", "read")
        .has_count("page.patients.value", 3)
        .equals("page.patients.value.0.name", "Jordan Sample");
}

#[tokio::test]
async fn a_page_reads_its_own_window() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &["SELECT e/ehr_id/value", "LIMIT 50 OFFSET 100"],
        json("template-compositions.json"),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    viewer
        .app
        .get(format!("{TAB}?page=2&size=50"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("page.listing.value.index", 2)
        .equals("page.listing.value.size", 50);
}

#[tokio::test]
async fn a_patient_search_keeps_the_records_it_finds() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &["SELECT e/ehr_id/value", "e/ehr_id/value = $ehr0", EHR],
        json("template-compositions.json"),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    let posted = Posted {
        q: "Jordan",
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.search", "Jordan")
        .equals("page.today", serde_json::Value::Null)
        .has_count("page.listing.value.rows", 5);
}

#[tokio::test]
async fn a_patient_search_that_finds_nobody_lists_nothing() {
    let (viewer, session) = signed_in().await;
    serve(&viewer, 0).await;
    let posted = Posted {
        q: "Nobody",
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.listing.value.total", 0)
        .has_count("page.listing.value.rows", 0)
        .equals("page.tooMany", false);
}

#[tokio::test]
async fn a_patient_search_that_finds_too_many_says_so() {
    let (viewer, session) = signed_in().await;
    serve(&viewer, 57).await;
    let posted = Posted {
        q: "a",
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.tooMany", true)
        .has_count("page.listing.value.rows", 0);
}

#[tokio::test]
async fn a_period_compares_the_start_of_the_context() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &[
            "SELECT e/ehr_id/value",
            "c/context/start_time/value >= $from",
        ],
        json("template-compositions.json"),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    let posted = Posted {
        days: Some(30),
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.days", 30)
        .equals("page.listing.value.total", 2914);
}

#[tokio::test]
async fn a_composer_is_compared_as_a_parameter() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &[
            "SELECT e/ehr_id/value",
            "c/composer/name = $composer0",
            "Lee Sample",
        ],
        json("template-compositions.json"),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    let posted = Posted {
        composer: &["Lee Sample"],
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.composers.0", "Lee Sample");
}

#[tokio::test]
async fn what_the_patient_composed_is_picked_without_a_name() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &[
            "SELECT e/ehr_id/value",
            "= $template AND ((NOT EXISTS c/composer/name ",
        ],
        json("template-compositions.json"),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    let posted = Posted {
        patient: true,
        ..Posted::default()
    };
    narrowed(&viewer, &session, &posted)
        .await
        .assert_inertia()
        .equals("page.patient", true)
        .has_count("page.composers", 0)
        .equals("page.listing.value.rows.1.composer.relationship", "mother")
        .equals("page.listing.value.rows.4.composer.patient", true);
}

#[tokio::test]
async fn a_template_no_composition_uses_lists_nothing() {
    let (viewer, session) = signed_in().await;
    let none = |rows: &str| {
        ResponseTemplate::new(200).set_body_raw(
            format!(r#"{{"columns":[{{"name":"c"}}],"rows":{rows}}}"#),
            "application/json",
        )
    };
    answers(&viewer, &["SELECT COUNT"], none("[[0]]"), 1).await;
    answers(&viewer, &["$template"], none("[]"), 1).await;
    viewer
        .app
        .get(TAB)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("page.listing.value.total", 0)
        .has_count("page.listing.value.rows", 0)
        .has_count("page.patients.value", 0);
}

#[tokio::test]
async fn a_refused_list_is_drawn_with_its_status() {
    let (viewer, session) = signed_in().await;
    answers(
        &viewer,
        &["SELECT e/ehr_id/value"],
        ResponseTemplate::new(403),
        1,
    )
    .await;
    serve(&viewer, 1).await;
    viewer
        .app
        .get(TAB)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("page.listing.state", "failed")
        .equals("page.listing.failure.status", 403);
}

#[tokio::test]
async fn a_template_the_cdr_does_not_hold_is_not_found() {
    let (viewer, session) = signed_in().await;
    serve(&viewer, 1).await;
    viewer
        .app
        .get("/templates/Example%20absent.v1/compositions")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}
