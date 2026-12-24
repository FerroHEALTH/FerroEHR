// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log over a `wiremock` CDR: the page reads one page of
//! the draft access log package's `GET {ext}ehr/{ehr_id}/access_log` since
//! thirty days back, with the person's own reads, and one record through
//! `GET {ext}ehr/{ehr_id}/access_log/{uid}`; each refusal is drawn as its
//! failure.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path, query_param, query_param_contains, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The log of the invented EHR.
const LOG: &str =
    "/ferroehr/rest/extensions/v1/ehr/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/access_log";

/// The uid of the fixture's justified read.
const ENTRY: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a01";

/// The uid of the fixture's tombstone.
const TOMBSTONE: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a04";

/// Answers the log's `GET` at `at` with `status` and the fixture `name`, when
/// one is given.
async fn answer(viewer: &Viewer, at: String, status: u16, name: Option<&str>) {
    let mut response = ResponseTemplate::new(status);
    if let Some(name) = name {
        response = response.set_body_raw(fixture(name).expect("a fixture"), "application/json");
    }
    Mock::given(method("GET"))
        .and(path(at))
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
    Mock::given(method("GET"))
        .and(path(LOG))
        .and(query_param("include_self", "true"))
        .and(query_param("offset", "0"))
        .and(query_param("fetch", "1000"))
        .and(query_param_contains("from", "T"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("access-log-page.json").expect("a fixture"),
            "application/json",
        ))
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

/// Mounts one answer of the log to the queries `asked`, its first record
/// repeated `rows` times.
#[expect(
    clippy::disallowed_types,
    reason = "a page of the log is made of one fixture record, member by member"
)]
async fn answer_rows(viewer: &Viewer, asked: &[(&'static str, &'static str)], rows: usize) {
    let page = fixture("access-log-page.json").expect("a fixture");
    let mut page: serde_json::Value = serde_json::from_str(&page).expect("JSON");
    let first = page.pointer("/entries/0").expect("a record").clone();
    *page.pointer_mut("/entries").expect("the records") = vec![first; rows].into();
    let mut mock = Mock::given(method("GET")).and(path(LOG));
    for (name, value) in asked {
        mock = mock.and(query_param(*name, *value));
    }
    mock.respond_with(ResponseTemplate::new(200).set_body_json(page))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_long_period_is_read_in_parts_that_end_at_one_instant() {
    let (viewer, session) = signed_in().await;
    let at = "2026-12-18T10:00:00Z";
    answer_rows(&viewer, &[("offset", "0"), ("to", at)], 1000).await;
    answer_rows(&viewer, &[("offset", "1000"), ("to", at)], 2).await;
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
            .filter(|request| request.url.path() == LOG)
            .all(|request| request.url.query_pairs().all(|(name, _)| name != "from")),
        "everything the CDR holds has no first instant"
    );
}

#[tokio::test]
async fn the_list_carries_no_justification_reason_or_credential_subject() {
    let (viewer, session) = signed_in().await;
    answer(&viewer, LOG.to_owned(), 200, Some("access-log-page.json")).await;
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
    answer(&viewer, LOG.to_owned(), 403, None).await;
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
    answer(&viewer, LOG.to_owned(), 409, None).await;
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
    answer(
        &viewer,
        format!("{LOG}/{ENTRY}"),
        200,
        Some("access-log-entry.json"),
    )
    .await;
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
    answer(
        &viewer,
        format!("{LOG}/{TOMBSTONE}"),
        200,
        Some("access-log-tombstone.json"),
    )
    .await;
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
    answer(&viewer, format!("{LOG}/{ENTRY}"), 404, None).await;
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
    format!(
        r#"{{"offset":0,"fetch":1000,"entries":[{}]}}"#,
        entries.join(",")
    )
}

#[tokio::test]
async fn the_export_holds_every_record_once_while_the_log_grows_and_asks_by_no_clock() {
    let (viewer, session) = signed_in().await;
    // The log holds the records 1 to 1002, and two more reach its head between the two pages, so
    // the second page repeats the last two of the first.
    for (offset, answered) in [("0", page((3..=1002).rev())), ("1000", page((1..=4).rev()))] {
        Mock::given(method("GET"))
            .and(path(LOG))
            .and(query_param("include_self", "true"))
            .and(query_param("offset", offset))
            .and(query_param("fetch", "1000"))
            .and(query_param_is_missing("from"))
            .and(query_param_is_missing("to"))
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
    Mock::given(method("GET"))
        .and(path(LOG))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"entries":[{"n":1}]}"#, "application/json"),
        )
        .mount(&viewer.cdr)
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
            "0",
            ResponseTemplate::new(200).set_body_raw(page((3..=1002).rev()), "application/json"),
        ),
        ("1000", ResponseTemplate::new(409)),
    ] {
        Mock::given(method("GET"))
            .and(path(LOG))
            .and(query_param("offset", offset))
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

/// The patient list leaves out a record under a restriction of processing,
/// and a reviewer still reads who accessed it.
#[tokio::test]
async fn a_record_the_patient_list_leaves_out_opens_its_log() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"patients":[],"total":0}"#, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    answer(&viewer, LOG.to_owned(), 200, Some("access-log-page.json")).await;
    answer(
        &viewer,
        format!("{LOG}/{TOMBSTONE}"),
        200,
        Some("access-log-tombstone.json"),
    )
    .await;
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
