// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log over a `wiremock` CDR: the page reads one page of the
//! AQL query over `ACCESS_LOG_ENTRY` since thirty days back, with the person's
//! own reads, and one record by its uid; a record its subject restricted is
//! asked again without the EHR as the query's scope; each refusal is drawn as
//! its failure.

use laravel::testing::MakesHttpRequests as _;
use serde_json::value::RawValue;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The query endpoint the log is read through.
const QUERY: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// What every query over the log says, and no other query of the pages does.
const LOG: &str = "FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr_id";

/// The header that names the EHR as a query's scope.
const SCOPE: &str = "openehr-ehr-id";

/// The uid of the fixture's justified read.
const ENTRY: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a01";

/// The uid of the fixture's tombstone.
const TOMBSTONE: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a04";

/// The part of a query's body a test holds.
#[derive(serde::Serialize)]
struct Asked<'a> {
    offset: usize,
    fetch: u16,
    query_parameters: std::collections::BTreeMap<&'a str, &'a str>,
}

/// A query for the page at `offset` under `values`, beside the EHR.
fn asked<'a>(offset: usize, values: &[(&'a str, &'a str)]) -> Asked<'a> {
    let mut query_parameters: std::collections::BTreeMap<_, _> = values.iter().copied().collect();
    query_parameters.insert("ehr_id", EHR);
    Asked {
        offset,
        fetch: 1000,
        query_parameters,
    }
}

/// The result set whose rows are the records `entries`, each in its own text.
fn result_set<'a>(entries: impl Iterator<Item = &'a str>) -> String {
    let rows: Vec<String> = entries.map(|entry| format!("[{entry}]")).collect();
    format!(r#"{{"q":"","columns":[],"rows":[{}]}}"#, rows.join(","))
}

/// The records of a fixture: the entries of a page, or the one record it is.
fn records(name: &str) -> Vec<Box<RawValue>> {
    #[derive(serde::Deserialize)]
    struct Page {
        entries: Vec<Box<RawValue>>,
    }
    let text = fixture(name).expect("a fixture");
    match serde_json::from_str::<Page>(&text) {
        Ok(page) => page.entries,
        Err(_) => vec![RawValue::from_string(text).expect("JSON")],
    }
}

/// The answer whose rows are the records of the fixture `name`.
fn read(name: &str) -> ResponseTemplate {
    let body = result_set(records(name).iter().map(|record| record.get()));
    ResponseTemplate::new(200).set_body_raw(body, "application/json")
}

/// Answers every query over the log with `response`.
async fn answer(viewer: &Viewer, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(body_string_contains(LOG))
        .respond_with(response)
        .mount(&viewer.cdr)
        .await;
}

/// A signed-in viewer with the record's reads mounted, and its session.
async fn signed_in() -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    (viewer, session)
}

#[tokio::test]
async fn the_access_log_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .await
        .assert_redirect_to("/sign-in");
    viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{ENTRY}"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_list_reads_the_window_with_the_persons_own_reads() {
    let (viewer, session) = signed_in().await;
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(header(SCOPE, EHR))
        .and(body_string_contains(LOG))
        .and(body_string_contains("l/time_recorded/value >= $from"))
        .and(body_partial_json(asked(0, &[])))
        .respond_with(read("access-log-page.json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/AccessLog")
        .equals("log.state", "read")
        .equals("log.value.days", 30)
        .equals("log.value.capped", false)
        .has_count("log.value.rows", 4)
        .equals("log.value.rows.0.kind", "entry")
        .equals("log.value.rows.0.uid", ENTRY)
        .equals("log.value.rows.0.accessor.name", "Dr Pat Example")
        .equals("log.value.rows.0.accessor.kind.code", "person")
        .equals("log.value.rows.0.accessor.roles.0", "Attending physician")
        .equals(
            "log.value.rows.0.accessor.provider",
            "example register / 00001234",
        )
        .equals("log.value.rows.0.action.code", "R")
        .equals("log.value.rows.0.outcome.code", "granted")
        .equals("log.value.rows.0.ground", "justification")
        .equals(
            "log.value.rows.0.reached.0.template",
            "example.vital_signs.v1",
        )
        .equals("log.value.rows.0.ownLogRead", false)
        .equals("log.value.rows.1.accessor.isSubject", true)
        .equals("log.value.rows.1.ownLogRead", true)
        .equals("log.value.rows.2.outcome.code", "refused")
        .equals("log.value.rows.2.ground", "emergency")
        .equals("log.value.rows.2.accessor.login", "casey.demo")
        .equals("log.value.rows.2.reached.0.delivered", false)
        .equals("log.value.rows.3.kind", "tombstone")
        .equals("log.value.rows.3.removed", "2026-12-15T00:00:00.000Z");
}

/// The party the invented accessor refers to (`named-parties.json`).
const PARTY: &str = "3d00dd00-0000-4000-8000-000000000002";

/// A party no fixture holds.
const STRANGER: &str = "3d00dd00-0000-4000-8000-000000000099";

/// The fixture's entry, its accessor a reference to the party `id` alone, as
/// FerroEHR records a bound one.
fn referring(id: &str) -> String {
    let text = fixture("access-log-entry.json").expect("a fixture");
    let mut entry: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let party = entry
        .pointer_mut("/accessor/party")
        .expect("the accessor's party");
    *party = serde_json::from_str(&format!(
        r#"{{"_type":"PARTY_IDENTIFIED","external_ref":{{"_type":"PARTY_REF","namespace":"demographic",
            "type":"PERSON","id":{{"_type":"HIER_OBJECT_ID","value":"{id}"}}}}}}"#
    ))
    .expect("a party");
    entry.to_string()
}

/// Answers the read of the names, asked for at most once, with `response`.
async fn name_with(viewer: &Viewer, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(body_string_contains(
            "SELECT p FROM PARTY p WHERE p/uid/value LIKE $p0",
        ))
        .respond_with(response)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// The CDR's answer with the one party PARTY names.
fn the_party() -> ResponseTemplate {
    let text = fixture("named-parties.json").expect("a fixture");
    let named: std::collections::BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(&text).expect("JSON");
    let set = named.get(PARTY).expect("the party").get().to_owned();
    ResponseTemplate::new(200).set_body_raw(set, "application/json")
}

/// Answers the log with the entries of `accessors`, one each.
async fn log_of(viewer: &Viewer, accessors: &[&str]) {
    let entries: Vec<String> = accessors.iter().map(|id| referring(id)).collect();
    let body = result_set(entries.iter().map(String::as_str));
    answer(
        viewer,
        ResponseTemplate::new(200).set_body_raw(body, "application/json"),
    )
    .await;
}

#[tokio::test]
async fn an_accessor_the_log_refers_to_is_named_where_the_reader_may_read_the_party() {
    let (viewer, session) = signed_in().await;
    log_of(&viewer, &[PARTY, STRANGER, PARTY]).await;
    name_with(&viewer, the_party()).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("log.value.rows.0.accessor.name", "Dr Pat Example")
        .equals("log.value.rows.0.accessor.unnamed", Option::<String>::None)
        .equals("log.value.rows.1.accessor.name", Option::<String>::None)
        .equals("log.value.rows.1.accessor.unnamed", "hidden")
        .equals("log.value.rows.2.accessor.name", "Dr Pat Example");
    assert!(
        !page.text().contains(STRANGER),
        "the page holds no id of a party the reader may not read"
    );
}

#[tokio::test]
async fn an_accessor_goes_unnamed_when_the_read_of_the_names_is_refused() {
    let (viewer, session) = signed_in().await;
    log_of(&viewer, &[PARTY]).await;
    name_with(&viewer, ResponseTemplate::new(403)).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("log.state", "read")
        .equals("log.value.rows.0.accessor.unnamed", "failed");
}

#[tokio::test]
async fn one_entry_names_the_accessor_it_refers_to() {
    let (viewer, session) = signed_in().await;
    log_of(&viewer, &[PARTY]).await;
    name_with(&viewer, the_party()).await;
    viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{ENTRY}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("entry.value.accessor.name", "Dr Pat Example");
}

/// Mounts one answer of the log to the page at `offset` up to `to`, its first
/// record repeated `rows` times.
async fn answer_rows(viewer: &Viewer, offset: usize, to: &str, rows: usize) {
    let held = records("access-log-page.json");
    let first = held.first().expect("a record").get();
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(body_string_contains(LOG))
        .and(body_partial_json(asked(offset, &[("to", to)])))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            result_set(std::iter::repeat_n(first, rows)),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_long_period_is_read_in_parts_that_end_at_one_instant() {
    let (viewer, session) = signed_in().await;
    let at = "2026-12-18T10:00:00Z";
    answer_rows(&viewer, 0, at, 1000).await;
    answer_rows(&viewer, 1000, at, 2).await;
    for (offset, rows, capped) in [(0, 1000, true), (1000, 2, false)] {
        let page = viewer
            .app
            .get(format!(
                "/patients/{EHR}/access-log?all=true&offset={offset}&at={at}"
            ))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("log.value.days", Option::<u16>::None)
            .equals("log.value.offset", offset)
            .equals("log.value.at", at)
            .has_count("log.value.rows", rows)
            .equals("log.value.capped", capped);
    }
    let received = viewer.cdr.received_requests().await.expect("the requests");
    assert!(
        received
            .iter()
            .filter_map(|request| std::str::from_utf8(&request.body).ok())
            .filter(|body| body.contains(LOG))
            .all(|body| !body.contains("$from")),
        "everything the CDR holds has no first instant"
    );
}

#[tokio::test]
async fn the_list_carries_no_justification_reason_or_credential_subject() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, read("access-log-page.json")).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    let body = page.text();
    for withheld in ["Second opinion for the treating team", "synthetic-subject"] {
        assert!(!body.contains(withheld), "the page carries no {withheld:?}");
    }
}

#[tokio::test]
async fn a_list_the_cdr_refuses_is_drawn_as_its_failure() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, ResponseTemplate::new(403)).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("log.state", "failed")
        .equals("log.failure.kind", "forbidden")
        .equals("log.failure.status", 403);
}

#[tokio::test]
async fn a_list_without_the_audit_store_is_drawn_as_its_refusal() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, ResponseTemplate::new(409)).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("log.state", "failed")
        .equals("log.failure.kind", "refused")
        .equals("log.failure.status", 409);
}

#[tokio::test]
async fn an_entry_is_drawn_with_its_ground_client_and_request() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, read("access-log-entry.json")).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{ENTRY}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/AccessLogEntry")
        .equals("entry.state", "read")
        .equals("entry.value.kind", "entry")
        .equals("entry.value.uid", ENTRY)
        .equals("entry.value.operation", "getComposition")
        .equals("entry.value.purposes.0", "treatment")
        .equals("entry.value.authorisations.0.code", "justification")
        .equals("entry.value.client", "example-epd")
        .equals("entry.value.requestId", "req-0001")
        .equals(
            "entry.value.reached.0.version",
            "c7e2d1f0-4a5b-4c6d-8e7f-90a1b2c3a4b1::cdr.example.org::1",
        );
    assert!(
        !page.text().contains("Second opinion for the treating team"),
        "the entry page carries no justification reason"
    );
}

#[tokio::test]
async fn a_tombstone_is_drawn_with_its_removal() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, read("access-log-tombstone.json")).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{TOMBSTONE}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("entry.value.kind", "tombstone")
        .equals("entry.value.removed", "2026-12-15T00:00:00.000Z")
        .equals("entry.value.grounds.0", "Retention period ended");
}

#[tokio::test]
async fn an_entry_the_log_does_not_hold_is_drawn_as_its_refusal() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, read_nothing()).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{ENTRY}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("entry.state", "failed")
        .equals("entry.failure.kind", "refused")
        .equals("entry.failure.status", 404);
}

/// The answer with no row.
fn read_nothing() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(result_set(std::iter::empty()), "application/json")
}

/// The export as the page posts it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Export {
    ehr_id: &'static str,
}

/// The invented record `number`, written with the spaces another writer would
/// leave out.
fn record(number: usize) -> String {
    format!(
        r#"{{ "_type": "ACCESS_LOG_ENTRY", "uid": {{ "value": "synthetic-{number}" }}, "n": 1.0 }}"#
    )
}

/// A page of the invented records `numbers`, newest first.
fn page(numbers: impl Iterator<Item = usize>) -> String {
    let entries: Vec<String> = numbers.map(record).collect();
    result_set(entries.iter().map(String::as_str))
}

#[tokio::test]
async fn the_export_holds_every_record_once_while_the_log_grows_and_asks_by_no_clock() {
    let (viewer, session) = signed_in().await;
    // The log holds the records 1 to 1002, and two more reach its head between the two pages, so
    // the second page repeats the last two of the first.
    for (offset, answered) in [(0, page((3..=1002).rev())), (1000, page((1..=4).rev()))] {
        Mock::given(method("POST"))
            .and(path(QUERY))
            .and(body_string_contains(format!(
                "{LOG} ORDER BY l/time_recorded/value DESC"
            )))
            .and(body_partial_json(asked(offset, &[])))
            .respond_with(ResponseTemplate::new(200).set_body_raw(answered, "application/json"))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
    }
    let file = viewer
        .app
        .post("/access-log/export")
        .cookie(SESSION_COOKIE, &session)
        .json(Export { ehr_id: EHR })
        .await;
    file.assert_ok();
    file.assert_header("cache-control", "no-store");
    let named = file.header("content-disposition").expect("a file name");
    assert!(
        named.starts_with("attachment; filename=\"access-log-"),
        "{named}"
    );
    assert!(
        !named.contains("7d2f9a1c"),
        "the name says nothing of whose log it is"
    );
    let every: Vec<String> = (1..=1002).rev().map(record).collect();
    assert_eq!(
        file.text(),
        format!(r#"{{"entries":[{}]}}"#, every.join(",")),
        "each record once, newest first, in the text the CDR sent"
    );
}

#[tokio::test]
async fn an_export_of_records_without_a_uid_is_no_file() {
    let (viewer, session) = signed_in().await;
    let unnamed = result_set(std::iter::once(r#"{"n":1}"#));
    answer(
        &viewer,
        ResponseTemplate::new(200).set_body_raw(unnamed, "application/json"),
    )
    .await;
    let refused = viewer
        .app
        .post("/access-log/export")
        .cookie(SESSION_COOKIE, &session)
        .json(Export { ehr_id: EHR })
        .await;
    assert_eq!(refused.status(), http::StatusCode::BAD_GATEWAY);
    assert!(refused.header("content-disposition").is_none());
}

#[tokio::test]
async fn an_export_with_a_page_that_fails_is_no_file() {
    let (viewer, session) = signed_in().await;
    for (offset, answer) in [
        (
            0,
            ResponseTemplate::new(200).set_body_raw(page((3..=1002).rev()), "application/json"),
        ),
        (1000, ResponseTemplate::new(409)),
    ] {
        Mock::given(method("POST"))
            .and(path(QUERY))
            .and(body_string_contains(LOG))
            .and(body_partial_json(asked(offset, &[])))
            .respond_with(answer)
            .mount(&viewer.cdr)
            .await;
    }
    let refused = viewer
        .app
        .post("/access-log/export")
        .cookie(SESSION_COOKIE, &session)
        .json(Export { ehr_id: EHR })
        .await;
    assert_eq!(refused.status(), http::StatusCode::CONFLICT);
    assert!(refused.header("content-disposition").is_none());
}

/// The CDR tells nobody whom a record under a restriction is about and answers
/// `404` to a query scoped to it, and a reviewer still reads who accessed it.
#[tokio::test]
async fn a_record_the_cdr_does_not_name_opens_its_log() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(header(SCOPE, EHR))
        .and(body_string_contains(LOG))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(body_string_contains(LOG))
        .and(body_partial_json(asked(0, &[("uid", ENTRY)])))
        .respond_with(read_nothing())
        .with_priority(3)
        .mount(&viewer.cdr)
        .await;
    answer(&viewer, read("access-log-page.json")).await;
    for (at, component) in [
        (String::from("access-log"), "Record/AccessLog"),
        (format!("access-log/{TOMBSTONE}"), "Record/AccessLogEntry"),
    ] {
        let page = viewer
            .app
            .get(format!("/patients/{EHR}/{at}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .component(component)
            .equals("record", ());
    }
    viewer
        .app
        .get(format!("/patients/{EHR}/access-log/{ENTRY}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

/// A reviewer who is no administrator reads the log of a record under a
/// restriction of processing (GDPR Art. 18): the page names nobody, and the
/// refusal of the name is no failed part of it.
#[tokio::test]
async fn a_reviewer_reads_the_log_of_a_record_refused_to_them() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for refused in [
        format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"),
        String::from("/ferroehr/rest/extensions/v1/admin/restriction"),
    ] {
        Mock::given(method("GET"))
            .and(path(refused))
            .respond_with(ResponseTemplate::new(403))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
    }
    answer(&viewer, read("access-log-page.json")).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/AccessLog")
        .equals("record", ())
        .equals("log.state", "read");
}

/// A user the CDR refuses the log without the EHR as its scope, as it does a
/// patient, is told what the first answer said.
#[tokio::test]
async fn a_refusal_of_the_second_read_keeps_the_first_answer() {
    let (viewer, session) = signed_in().await;
    Mock::given(method("POST"))
        .and(path(QUERY))
        .and(header(SCOPE, EHR))
        .and(body_string_contains(LOG))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(2)
        .mount(&viewer.cdr)
        .await;
    answer(&viewer, ResponseTemplate::new(403)).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access-log"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("log.state", "failed")
        .equals("log.failure.status", 404);
}
