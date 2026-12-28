// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list over a `wiremock` CDR: a page and a search are AQL with
//! the user's own credential, a search term is a query parameter and never in
//! a request line, and a reveal reads the EHR's status.

use std::collections::BTreeMap;

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{header, method, path, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, AQL, RECORDS, SESSION_COOKIE, STATUS, Viewer, fixture};

/// What a search of the persons selects first.
const PERSONS: &str = "SELECT p FROM PERSON p WHERE ";

/// The count of a page's records.
const COUNT: &str = "SELECT COUNT(e/ehr_id/value) FROM EHR e";

/// A result set of no row.
const NONE: &str = r#"{"columns":[],"rows":[]}"#;

/// The record of the first invented patient.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// A count of `total`.
fn count(total: u64) -> String {
    format!(r##"{{"columns":[{{"name":"#0"}}],"rows":[[{total}]]}}"##)
}

/// Answers each query for records that holds every one of `parts` with the
/// invented page, and its count.
async fn serves(viewer: &Viewer, parts: &[&str]) {
    let page = fixture("patients.json").expect("a fixture");
    viewer
        .serve_people(parts, page)
        .await
        .expect("the patients");
    viewer.serve_queried(&[COUNT], count(5)).await;
}

/// The page a search for `term` draws.
async fn searched(viewer: &Viewer, session: &str, term: &str) -> TestResponse {
    viewer
        .app
        .post("/patients")
        .form(BTreeMap::from([("q", term)]))
        .cookie(SESSION_COOKIE, session)
        .await
}

/// The bodies of the queries the CDR was asked, in turn.
async fn queries(viewer: &Viewer) -> Vec<String> {
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    received
        .iter()
        .filter(|request| request.url.path() == AQL)
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect()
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
    serves(&viewer, &["LIMIT 50 OFFSET 50"]).await;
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
        .equals("patients.listing.value.more", false)
        .equals("patients.listing.value.index", 1)
        .equals("patients.listing.value.size", 50)
        .has_count("patients.listing.value.rows", 5)
        .equals("patients.listing.value.rows.0.name", "Jordan Sample")
        .equals("patients.listing.value.rows.0.birthDate", "1980-01-01")
        .equals("patients.listing.value.rows.0.sex", "Female")
        .equals("patients.listing.value.rows.0.subjectLast", "4821")
        .equals(
            "patients.listing.value.rows.0.created",
            "2026-12-18T09:42:11.204Z",
        )
        .equals("patients.listing.value.rows.2.modifiable", false)
        .equals("patients.listing.value.rows.4.name", ());
    let asked = queries(&viewer).await;
    assert_eq!(asked.len(), 3, "the page, its count and its persons");
    assert!(
        asked
            .iter()
            .any(|query| query
                .contains("p/details/items/value/id matches {$i0, $i1, $i2, $i3, $i4}")),
        "one query names every person of the page: {asked:?}"
    );
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let bearer = format!("Bearer {ACCESS}");
    for request in received.iter().filter(|one| one.url.path() == AQL) {
        let sent = request.headers.get("authorization");
        assert_eq!(sent.and_then(|sent| sent.to_str().ok()), Some(&*bearer));
    }
}

#[tokio::test]
async fn a_search_finds_the_persons_and_then_their_records() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let record = fixture("record.json").expect("a fixture");
    viewer
        .serve_people(&["example.mrn", "SYN-000-4821", "$s0"], record)
        .await
        .expect("the patients");
    viewer.serve_queried(&[COUNT, "$s0"], count(1)).await;
    let page = searched(&viewer, &session, " jordan 01-01-1980 ").await;
    page.assert_ok();
    page.assert_inertia()
        .component("Patients")
        .equals("patients.search", "jordan 01-01-1980")
        .equals("patients.listing.state", "read")
        .equals("patients.listing.value.total", 1)
        .equals("patients.listing.value.rows.0.name", "Jordan Sample");
    let asked = queries(&viewer).await;
    let persons: Vec<_> = asked.iter().filter(|one| one.contains(PERSONS)).collect();
    assert_eq!(persons.len(), 2, "one per place a date can be: {persons:?}");
    for person in persons {
        assert!(person.contains("*Jordan*") && person.contains("1980-01-01"));
    }
    assert_eq!(asked.len(), 4, "a found person is not read again");
    for request in viewer.cdr.received_requests().await.unwrap_or_default() {
        let line = request.url.as_str();
        assert!(
            !line.contains("jordan") && !line.contains("1980"),
            "a search term reached a request line"
        );
    }
}

#[tokio::test]
async fn a_search_that_finds_nobody_asks_for_no_record() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_queried(&[PERSONS], NONE).await;
    searched(&viewer, &session, "nobody")
        .await
        .assert_inertia()
        .equals("patients.listing.value.total", 0)
        .equals("patients.listing.value.more", false)
        .has_count("patients.listing.value.rows", 0);
    assert!(
        queries(&viewer)
            .await
            .iter()
            .all(|query| query.contains(PERSONS)),
        "no person, so no record is asked for"
    );
}

/// The page says that a search found more persons than it shows records of.
#[tokio::test]
async fn a_search_of_too_many_persons_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let party = |index: u32| {
        format!(
            r#"[{{"_type":"PERSON","name":{{"_type":"DV_TEXT","value":"Person"}},
            "archetype_node_id":"openEHR-DEMOGRAPHIC-PERSON.own.v1",
            "uid":{{"_type":"OBJECT_VERSION_ID","value":"5e00dd00-0000-7000-8000-{index:012}::synthetic.cdr::1"}},
            "identities":[{{"_type":"PARTY_IDENTITY","name":{{"_type":"DV_TEXT","value":"Name"}},
            "archetype_node_id":"at0001","details":{{"_type":"ITEM_TREE",
            "name":{{"_type":"DV_TEXT","value":"Name"}},"archetype_node_id":"at0002"}}}}]}}]"#
        )
    };
    let many: Vec<String> = (0..51).map(party).collect();
    viewer
        .serve_queried(
            &[PERSONS],
            format!(r#"{{"columns":[],"rows":[{}]}}"#, many.join(",")),
        )
        .await;
    viewer.serve_queried(&[RECORDS, "$s49"], NONE).await;
    viewer.serve_queried(&[COUNT, "$s49"], count(0)).await;
    searched(&viewer, &session, "a")
        .await
        .assert_inertia()
        .equals("patients.listing.state", "read")
        .equals("patients.listing.value.more", true);
}

/// AQL answers no row for an archived record, so it is read by itself.
#[tokio::test]
async fn an_ehr_id_finds_the_record_aql_leaves_out() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_queried(&[RECORDS, EHR], NONE).await;
    let status = fixture("ehr-status.json")
        .expect("a fixture")
        .replace(r#""is_queryable": true"#, r#""is_queryable": false"#);
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ferroehr-notices", "archived=2026-12-20T08:30:00Z")
                .set_body_raw(status, "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_subject().await.expect("the persons");
    searched(&viewer, &session, EHR)
        .await
        .assert_inertia()
        .equals("patients.listing.value.total", 1)
        .equals("patients.listing.value.rows.0.name", "Jordan Sample")
        .equals("patients.listing.value.rows.0.queryable", false)
        .equals(
            "patients.listing.value.rows.0.archivedAt",
            "2026-12-20T08:30:00Z",
        );
}

/// An administrator lifts a restriction, so the EHR id of a record the CDR
/// names to nobody opens its legal marks; one no EHR has finds nothing.
#[tokio::test]
async fn an_ehr_id_opens_the_record_the_cdr_does_not_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_queried(&[RECORDS], NONE).await;
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(404))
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
    searched(&viewer, &session, EHR)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
    searched(&viewer, &session, "0b1c2d3e-4f50-4617-8293-a4b5c6d7e8f9")
        .await
        .assert_inertia()
        .equals("patients.listing.value.total", 0);
}

#[tokio::test]
async fn a_query_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    searched(&viewer, &session, "a")
        .await
        .assert_inertia()
        .equals("patients.listing.state", "failed")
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

/// What a narrowed page posts.
#[derive(serde::Serialize)]
struct Narrowed<'a> {
    q: &'a str,
    read_only: bool,
}

#[tokio::test]
async fn the_list_keeps_the_records_that_take_no_change() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves(
        &viewer,
        &["WHERE e/ehr_status/is_modifiable = false ORDER BY"],
    )
    .await;
    let page = viewer
        .app
        .post("/patients")
        .json(Narrowed {
            q: "",
            read_only: true,
        })
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("patients.readOnly", true)
        .equals("patients.listing.state", "read");
}
