// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships over a `wiremock` CDR: the page reads the
//! subject reference from the `EHR_STATUS`, the subject's relationships from
//! the CDR's `GET {extensions}care_relationship` and each carer once from
//! the Demographic API.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The care relationship list at the CDR.
const LIST: &str = "/ferroehr/rest/extensions/v1/care_relationship";

/// The invented carers at the CDR, each its path and its fixture.
const CARERS: [(&str, &str); 3] = [
    (
        "/ferroehr/rest/openehr/v1/demographic/person/4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01",
        "carer-person.json",
    ),
    (
        "/ferroehr/rest/openehr/v1/demographic/group/6b2d8f63-1c4e-4a7b-8d3f-2e9c6b8a4f02",
        "carer-group.json",
    ),
    (
        "/ferroehr/rest/openehr/v1/demographic/organisation/8d4fa085-3e6a-4c9d-8f51-40be8dac6b04",
        "carer-organisation.json",
    ),
];

/// A `200` answer carrying the fixture `name`.
fn answer(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// Mounts the record header's reads and the record's status.
async fn serve_status(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer("ehr-status.json"))
        .mount(&viewer.cdr)
        .await;
}

/// Mounts each carer, read once.
async fn serve_carers(viewer: &Viewer) {
    for (at, name) in CARERS {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
            .respond_with(answer(name))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
    }
}

#[tokio::test]
async fn the_care_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/care"))
        .await
        .assert_redirect_to(sign_in_to(format!("/patients/{EHR}/care")));
}

#[tokio::test]
async fn the_care_page_lists_the_subjects_relationships_with_their_carers() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("subject_id", "SYN-000-4821"))
        .and(query_param("subject_namespace", "example.mrn"))
        .and(query_param("at", "2026-12-18"))
        .and(query_param("all", "true"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(answer("care-relationships.json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    serve_carers(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care?at=2026-12-18&all=true"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Care")
        .equals("at", "2026-12-18")
        .equals("all", true)
        .has_count("care.value", 4)
        .equals("care.value.0.carer.value", "Dr Pat Example")
        .equals("care.value.0.role.text", "Attending physician")
        .equals("care.value.0.role.code", "ATND")
        .equals("care.value.0.from", "2026-12-16")
        .equals("care.value.0.until", Option::<String>::None)
        .equals("care.value.0.path", "direct")
        .equals("care.value.0.state", "live")
        .equals("care.value.1.carer.value", "Ward 4 nursing team")
        .equals("care.value.1.path", "team")
        .equals("care.value.2.until", "2020-06-30")
        .equals("care.value.2.state", "ended")
        .equals(
            "care.value.3.carer.value",
            "Regional Centre for Paediatric Endocrinology and Metabolic Diseases B.V.",
        );
    assert!(
        !page.text().contains("SYN-000-4821"),
        "the page never carries the subject id"
    );
}

#[tokio::test]
async fn a_list_without_a_day_asks_for_the_live_ones_today() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param_is_missing("at"))
        .and(query_param_is_missing("all"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("[]", "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("care.state", "read")
        .has_count("care.value", 0)
        .equals("all", false);
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("care.state", "failed")
        .equals("care.failure.kind", "forbidden")
        .equals("care.failure.status", 403);
}

#[tokio::test]
async fn a_status_the_cdr_refuses_fails_the_list_and_asks_for_no_relationship() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(200).set_body_raw("[]", "application/json"))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("care.state", "failed")
        .equals("care.failure.kind", "refused")
        .equals("care.failure.status", 404);
}

#[tokio::test]
async fn a_carer_the_cdr_refuses_is_drawn_on_its_rows_and_the_others_read() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(answer("care-relationships.json"))
        .mount(&viewer.cdr)
        .await;
    let [(person, _), (group, group_fixture), _] = CARERS;
    Mock::given(method("GET"))
        .and(path(person))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(group))
        .respond_with(answer(group_fixture))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care?all=true"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("care.state", "read")
        .equals("care.value.0.carer.state", "failed")
        .equals("care.value.0.carer.failure.status", 403)
        .equals("care.value.1.carer.value", "Ward 4 nursing team")
        .equals("care.value.2.carer.state", "failed");
}

#[tokio::test]
async fn a_day_outside_its_form_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let answer = viewer
        .app
        .get(format!("/patients/{EHR}/care?at=yesterday"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_status(400);
}
