// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's compositions over a `wiremock` CDR: a page is an AQL query
//! with the EHR id, the window and every filter value as parameters, beside
//! the count of the narrowed list and the values each filter offers, and a
//! read that fails is drawn as its failure.

use std::collections::BTreeMap;

use app::cdr::compositions::{COMPOSERS, Narrowing, TEMPLATES};
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, STATUS, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The part of an ad hoc query's body a mock matches: its AQL and its
/// parameters.
#[derive(Serialize)]
struct Asked<'a> {
    q: &'a str,
    query_parameters: &'a BTreeMap<String, String>,
}

/// A narrowing as the page posts it.
#[derive(Serialize)]
struct Posted<'a> {
    q: &'a str,
    template: &'a [&'a str],
    composer: &'a [&'a str],
    patient: bool,
}

/// `parameters` with the EHR id a query over one record always compares.
fn of_the_ehr(parameters: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut all = parameters.clone();
    all.insert(String::from("ehr_id"), EHR.to_owned());
    all
}

/// Mounts `name` as the answer to `aql` with `parameters`, expected once.
async fn answer(viewer: &Viewer, aql: &str, parameters: &BTreeMap<String, String>, name: &str) {
    let parameters = &of_the_ehr(parameters);
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked {
            q: aql,
            query_parameters: parameters,
        }))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the reads every page of the list makes beside its page: the
/// record's header, the narrowed count and the two filters' values.
async fn serve_beside(viewer: &Viewer, narrowing: &Narrowing) {
    viewer.serve_record().await.expect("the record's reads");
    let (count, parameters) = narrowing.count();
    answer(
        viewer,
        &count,
        &parameters,
        "count-record-compositions.json",
    )
    .await;
    let none = BTreeMap::new();
    answer(viewer, TEMPLATES, &none, "record-templates.json").await;
    answer(viewer, COMPOSERS, &none, "record-composers.json").await;
}

#[tokio::test]
async fn the_list_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/compositions"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_page_reads_the_compositions_the_count_and_the_filters() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let narrowing = Narrowing::default();
    let (page, parameters) = narrowing.page(50, 50);
    answer(&viewer, &page, &parameters, "record-compositions.json").await;
    serve_beside(&viewer, &narrowing).await;
    let response = viewer
        .app
        .get(format!("/patients/{EHR}/compositions?page=1&size=50"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    response.assert_ok();
    response
        .assert_inertia()
        .component("Record/Compositions")
        .equals("ehrId", EHR)
        .equals("record.value.name", "Jordan Sample")
        .equals("compositions.listing.state", "read")
        .equals("compositions.listing.value.total", 214)
        .equals("compositions.listing.value.index", 1)
        .equals("compositions.listing.value.size", 50)
        .has_count("compositions.listing.value.rows", 8)
        .equals(
            "compositions.listing.value.rows.1.template",
            "example.lab_report.v3",
        )
        .equals("compositions.listing.value.rows.1.version", 2)
        .equals(
            "compositions.listing.value.rows.1.draft",
            Option::<String>::None,
        )
        .equals("compositions.listing.value.rows.6.draft", "incomplete")
        .equals("compositions.listing.value.rows.3.composer.patient", true)
        .equals(
            "compositions.listing.value.rows.4.composer.relationship",
            "mother",
        )
        .equals(
            "compositions.listing.value.rows.4.composer.name",
            "Robin Sample",
        )
        .has_count("compositions.options.value.templates", 7)
        .has_count("compositions.options.value.composers", 6)
        .equals("compositions.options.value.composers.0", "City Lab");
}

#[tokio::test]
async fn a_narrowing_travels_as_parameters_of_the_query() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let narrowing = Narrowing {
        name: Some(String::from("vital")),
        templates: vec![String::from("example.vital_signs.v2")],
        composers: vec![String::from("Sam Example"), String::from("Lee Sample")],
        patient: true,
    };
    let (page, parameters) = narrowing.page(0, 25);
    answer(&viewer, &page, &parameters, "record-compositions.json").await;
    serve_beside(&viewer, &narrowing).await;
    let response = viewer
        .app
        .post(format!("/patients/{EHR}/compositions"))
        .json(Posted {
            q: " vital ",
            template: &["example.vital_signs.v2"],
            composer: &["Sam Example", "Lee Sample"],
            patient: true,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    response.assert_ok();
    response
        .assert_inertia()
        .equals("compositions.search", "vital")
        .equals("compositions.templates.0", "example.vital_signs.v2")
        .has_count("compositions.composers", 2)
        .equals("compositions.patient", true)
        .equals("compositions.listing.state", "read");
}

#[tokio::test]
async fn a_page_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let narrowing = Narrowing::default();
    let (page, parameters) = narrowing.page(0, 25);
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked {
            q: &page,
            query_parameters: &of_the_ehr(&parameters),
        }))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    serve_beside(&viewer, &narrowing).await;
    let response = viewer
        .app
        .get(format!("/patients/{EHR}/compositions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    response.assert_ok();
    response
        .assert_inertia()
        .equals("compositions.listing.state", "failed")
        .equals("compositions.listing.failure.status", 403)
        .equals("compositions.listing.failure.kind", "forbidden")
        .equals("compositions.options.state", "read")
        .equals("record.state", "read");
}

#[tokio::test]
async fn the_list_of_a_record_the_cdr_does_not_hold_is_not_found() {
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
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"rows":[[0]]}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!("/patients/{EHR}/compositions"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}
