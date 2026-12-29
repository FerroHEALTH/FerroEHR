// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships over a `wiremock` CDR: the page reads the
//! subject reference from the `EHR_STATUS`, the `PERSON` it is and that
//! person's care relationships with AQL, and each carer once from the
//! Demographic API.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR's answers are built from the canonical JSON fixtures"
)]

use laravel::testing::MakesHttpRequests as _;
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockBuilder, ResponseTemplate};

use crate::lost_answer::document;
use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The `PERSON` the subject of the invented EHR is.
pub(crate) const PERSON: &str = "5e00dd00-0000-7000-8000-000000000001";

/// Where the CDR takes a care relationship's versions.
pub(crate) const CONTRIBUTION: &str = "/ferroehr/rest/openehr/v1/demographic/contribution";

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

/// An AQL query of the signed-in user whose request holds `text` and `value`.
fn asked(text: &str, value: &str) -> MockBuilder {
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_string_contains(text))
        .and(body_string_contains(value))
}

/// The query of the care relationships of [`PERSON`].
fn care_query() -> MockBuilder {
    asked("CONTAINS PARTY_RELATIONSHIP r", PERSON)
}

/// Answers the query of whom the subject id of the invented EHR belongs to.
pub(crate) async fn serve_person(viewer: &Viewer) {
    asked("FROM PERSON p", "SYN-000-4821")
        .respond_with(answer("patient-persons.json"))
        .mount(&viewer.cdr)
        .await;
}

/// Answers `held`, each a care relationship and the code of its lifecycle
/// state, as those of the subject of the invented EHR.
async fn serve_held(viewer: &Viewer, held: &[(Value, &str)]) {
    serve_person(viewer).await;
    let rows: Vec<Value> = held
        .iter()
        .map(|(one, state)| json!([one, state]))
        .collect();
    care_query()
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "q": "", "rows": rows })))
        .mount(&viewer.cdr)
        .await;
}

/// Answers the list `relationships`, each complete, as the care relationships
/// of the subject of the invented EHR.
pub(crate) async fn serve_care(viewer: &Viewer, relationships: &Value) {
    let held: Vec<(Value, &str)> = relationships
        .as_array()
        .expect("a list")
        .iter()
        .map(|one| (one.clone(), "532"))
        .collect();
    serve_held(viewer, &held).await;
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
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_care_page_lists_the_subjects_relationships_with_their_carers() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    serve_care(&viewer, &document("care-relationships.json")).await;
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

/// The ended one is left out, and so is one stored as inactive, which the
/// access policy does not count.
#[tokio::test]
async fn a_list_without_a_day_shows_the_live_ones_today() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let listed = document("care-relationships.json");
    let held: Vec<(Value, &str)> = listed
        .as_array()
        .expect("a list")
        .iter()
        .cloned()
        .zip(["532", "553", "532", "800"])
        .collect();
    serve_held(&viewer, &held).await;
    let now: jiff::Timestamp = "2026-12-18T10:00:00Z".parse().expect("a moment");
    viewer.app.travel_to(now);
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("care.state", "read")
        .has_count("care.value", 2)
        .equals("care.value.0.role.code", "ATND")
        .equals("care.value.1.path", "team")
        .equals("all", false);
}

/// The care page of `query` over the relationships of
/// `care-relationships-judged.json`, the last of them stored as inactive,
/// while the access policy answers `policy`.
async fn judged(query: &str, policy: ResponseTemplate) -> laravel::testing::TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let mut held: Vec<(Value, &str)> = document("care-relationships-judged.json")
        .as_array()
        .expect("a list")
        .iter()
        .map(|one| (one.clone(), "532"))
        .collect();
    let unused = document("care-relationships.json")[0].take();
    held.push((unused, "800"));
    serve_held(&viewer, &held).await;
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/access_policy"))
        .respond_with(policy)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!("/patients/{EHR}/care?{query}"))
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// An access policy that lets access outlast a relationship by fourteen days.
fn fourteen_days() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "relationship_grace": { "_type": "DV_DURATION", "value": "P14D" }
    }))
}

#[tokio::test]
async fn a_relationship_stands_where_the_cdr_judges_it() {
    let page = judged("at=2026-12-18&all=true", fourteen_days()).await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("care.value", 6)
        // It ended on 10 December and the policy adds fourteen days, the 24th the last one.
        .equals("care.value.0.state", "grace")
        .equals("care.value.0.accessUntil", "2026-12-24")
        .equals("care.value.0.episode.issuer", "example.episodes")
        .equals("care.value.0.episode.id", "E-2026-118")
        .equals("care.value.1.state", "ended")
        .equals("care.value.1.accessUntil", Option::<String>::None)
        .equals("care.value.1.episode", Option::<String>::None)
        // A month holds from its first day to its last, and stands as it is stored.
        .equals("care.value.2.state", "live")
        .equals("care.value.2.from", "2026-05")
        .equals("care.value.2.until", "2026-12")
        .equals("care.value.3.state", "unreadable")
        // A last day its period leaves out is the first one it no longer holds.
        .equals("care.value.4.state", "grace")
        .equals("care.value.4.accessUntil", "2026-12-31")
        // The access policy counts no inactive one.
        .equals("care.value.5.state", "uncounted")
        .equals("unsure", false);
}

/// The last day of the grace still gives access, and the day after does not.
#[tokio::test]
async fn the_list_of_a_day_holds_those_in_their_grace() {
    for (day, listed) in [("2026-12-24", 3), ("2026-12-25", 2)] {
        let page = judged(&format!("at={day}"), fourteen_days()).await;
        page.assert_ok();
        page.assert_inertia().has_count("care.value", listed);
    }
}

#[tokio::test]
async fn a_policy_the_user_may_not_read_leaves_the_grace_open() {
    let page = judged("at=2026-12-18&all=true", ResponseTemplate::new(403)).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("care.value.0.state", "ended")
        .equals("unsure", true);
}

#[tokio::test]
async fn a_subject_nobody_at_the_cdr_is_has_no_relationship() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    // Before the persons `serve_status` answers with, whom the header asks for too.
    asked("FROM PERSON p", "SYN-000-4821")
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "q": "", "rows": [] })))
        .with_priority(1)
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
        .has_count("care.value", 0);
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    serve_person(&viewer).await;
    care_query()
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
        .and(path("/ferroehr/rest/extensions/v1/admin/restriction"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"restrictions":[]}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    asked("SELECT", "FROM")
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "q": "", "rows": [] })))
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
    serve_care(&viewer, &document("care-relationships.json")).await;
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
