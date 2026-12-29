// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The other records of the person a record is about, over a `wiremock` CDR:
//! the look-up by a pseudonym names them, and AQL does for any other subject.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string_contains, method, path, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{AQL, RECORDS, SESSION_COOKIE, STATUS, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The other record of the person.
const OTHER: &str = "b7e4d215-0c6a-4983-a1f2-5e3b9c8d3302";

/// A row of the query of records: the EHR `ehr` with the subject `id` of
/// `namespace`.
fn a_record(ehr: &str, id: &str, namespace: &str) -> String {
    format!(r#"["{ehr}","2024-05-21T08:40:00Z",true,true,"{id}","{namespace}"]"#)
}

/// A person has two records after a merge in the patient index, and one alone
/// reads as all there is (#8331). A record of another person is never told, and a
/// subject id that is no pseudonym is in no request line.
#[tokio::test]
async fn a_record_names_the_other_one_of_the_same_person_and_no_other_persons() {
    const ANOTHER: &str = "a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177";
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let rows = [
        a_record(EHR, "SYN-000-4821", "example.mrn"),
        a_record(OTHER, "SYN-000-4821", "urn:oid:2.999.7.1"),
        a_record(ANOTHER, "SYN-000-1177", "example.mrn"),
    ];
    viewer
        .serve_queried(&[RECORDS], format!(r#"{{"rows":[{}]}}"#, rows.join(",")))
        .await;
    viewer.serve_record().await.expect("the record's reads");
    for page in ["", "/problems", "/medication", "/results"] {
        viewer
            .app
            .get(format!("/patients/{EHR}{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .has_count("record.value.others", 1)
            .equals("record.value.others.0.ehrId", OTHER)
            .equals("record.value.others.0.created", "2024-05-21T08:40:00Z")
            .equals("record.value.othersUntold", true);
    }
    let asked = viewer.cdr.received_requests().await.expect("the requests");
    assert!(
        asked.iter().all(|one| one
            .url
            .query()
            .is_none_or(|query| !query.contains("SYN-000"))),
        "a subject id in a request line"
    );
}

/// The CDR tells of no other record, one it holds back among them, and the page
/// says nothing.
#[tokio::test]
async fn a_record_says_nothing_of_another_one_the_cdr_does_not_tell() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("record.state", "read")
        .has_count("record.value.others", 0)
        .equals("record.value.othersUntold", true)
        .equals("leftOut.state", "read")
        .has_count("leftOut.value.rows", 0);
}

/// The invented EHR's subject as a pseudonym.
const PSEUDONYM: &str = "c5a1f0de-6b27-4d38-8a94-0e7b1c2d3303";

/// Mounts a record whose subject is [`PSEUDONYM`], which its `PERSON` declares as
/// the subject of a record, and `answer` to the look-up by it.
async fn serve_pseudonym(viewer: &Viewer, answer: ResponseTemplate) {
    let status = fixture("ehr-status.json")
        .expect("a fixture")
        .replace("SYN-000-4821", PSEUDONYM);
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(200).set_body_raw(status, "application/json"))
        .mount(&viewer.cdr)
        .await;
    let plain = "\"_type\": \"DV_TEXT\",\n                \"value\": \"Record subject\"";
    let coded = r#""_type":"DV_CODED_TEXT","value":"Record subject","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"openehr_access"},"code_string":"record_subject"}"#;
    let persons = fixture("patient-persons.json").expect("a fixture");
    assert!(persons.contains(plain), "the element is named");
    let persons = persons
        .replace(plain, coded)
        .replace("SYN-000-4821", PSEUDONYM);
    viewer
        .serve_queried(&["SELECT p FROM PERSON p"], persons)
        .await;
    // A subject id that is a UUID could be a party's own id too.
    viewer
        .serve_queried(&["SELECT p FROM PARTY p"], r#"{"rows":[]}"#)
        .await;
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/ehr"))
        .and(query_param("subject_id", PSEUDONYM))
        .and(query_param("subject_namespace", "example.mrn"))
        .respond_with(answer)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_record().await.expect("the record's reads");
}

/// The look-up by a pseudonym names an archived record of the person too, which
/// AQL leaves out, so AQL is not asked (#8331).
#[tokio::test]
async fn a_record_of_a_pseudonym_names_the_other_one_the_cdr_links() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let ehr = fixture("ehr.json").expect("a fixture");
    let found = ResponseTemplate::new(200)
        .set_body_raw(ehr.clone(), "application/json")
        .append_header("link", "</styles.css>; rel=\"preload\"")
        .append_header(
            "link",
            format!("</ferroehr/rest/openehr/v1/ehr/{OTHER}>; rel=\"related\""),
        );
    serve_pseudonym(&viewer, found).await;
    Mock::given(method("GET"))
        .and(path(format!("/ferroehr/rest/openehr/v1/ehr/{OTHER}")))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ehr, "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(RECORDS))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .has_count("record.value.others", 1)
        .equals("record.value.others.0.ehrId", OTHER)
        .equals("record.value.others.0.created", "2019-03-03T08:12:00Z")
        .equals("record.value.othersUntold", false);
}

/// A look-up that finds no record tells nothing, so AQL is asked and the page says
/// what AQL leaves out.
#[tokio::test]
async fn a_record_the_look_up_does_not_find_says_what_is_left_out() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_pseudonym(&viewer, ResponseTemplate::new(404)).await;
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .has_count("record.value.others", 0)
        .equals("record.value.othersUntold", true);
}
