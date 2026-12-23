// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record the CDR refuses for want of a care relationship opens on a
//! purpose and a reason the user states, for that record and for a quarter
//! of an hour, and the reason leaves the server for the CDR alone.
//!
//! The stub CDR decides as a CDR does under an access policy with
//! justifications: `403` without a reason, `200` with one (draft access
//! control decision procedure, Refusals).

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use http::StatusCode;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, carried, fixture};

/// The record the user opens.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// Another record.
const OTHER: &str = "a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177";

/// A reason with letters no HTTP header carries as they are.
const REASON: &str = "Overdracht: één patiënt van de spoed";

/// The reason as its header carries it (RFC 3986 §2.1).
const SENT: &str = "Overdracht%3A%20%C3%A9%C3%A9n%20pati%C3%ABnt%20van%20de%20spoed";

/// A purposes answer that names headers of the deployment's own.
const LISTED: &str = r#"{
    "header": "x-example-purpose",
    "reason_header": "x-example-reason",
    "system": "http://terminology.hl7.org/CodeSystem/v3-ActReason",
    "codes": [
        { "code": "TREAT", "display": "treatment" },
        { "code": "ETREAT", "display": "Emergency Treatment" }
    ]
}"#;

/// The path of the status of `ehr`, the read that decides.
fn status_of(ehr: &str) -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{ehr}/ehr_status")
}

/// Answers the purposes read with `body`.
async fn serve_purposes(viewer: &Viewer, body: &str) {
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/access/purposes"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json"))
        .mount(&viewer.cdr)
        .await;
}

/// Refuses every record under `code`, but one asked for with the reason and
/// one of the purposes `admitted`.
async fn serve_policy(viewer: &Viewer, code: &str, admitted: &[&str]) {
    for purpose in admitted {
        for ehr in [EHR, OTHER] {
            Mock::given(method("GET"))
                .and(path(status_of(ehr)))
                .and(header("x-example-purpose", *purpose))
                .and(header("x-example-reason", SENT))
                .respond_with(ResponseTemplate::new(200).set_body_raw(
                    fixture("ehr-status.json").expect("a fixture"),
                    "application/json",
                ))
                .with_priority(2)
                .mount(&viewer.cdr)
                .await;
        }
    }
    for ehr in [EHR, OTHER] {
        Mock::given(method("GET"))
            .and(path(status_of(ehr)))
            .respond_with(ResponseTemplate::new(403).set_body_raw(
                format!(r#"{{"status":403,"title":"Forbidden","refusal":"{code}"}}"#),
                "application/problem+json",
            ))
            .with_priority(3)
            .mount(&viewer.cdr)
            .await;
    }
}

/// A viewer under a policy that admits `admitted` with a reason, and the
/// session of its user.
async fn under_a_policy(admitted: &[&str]) -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_purposes(&viewer, LISTED).await;
    serve_policy(&viewer, "refused-no-care-relationship", admitted).await;
    viewer.serve_record().await.expect("the record's reads");
    (viewer, session)
}

/// Posts `purpose` and `reason` for the record.
async fn state(viewer: &Viewer, session: &str, purpose: &str, reason: &str) -> TestResponse {
    viewer
        .app
        .post(format!("/patients/{EHR}/justification"))
        .form(BTreeMap::from([("purpose", purpose), ("reason", reason)]))
        .cookie(SESSION_COOKIE, session)
        .await
}

/// The page at `at`.
async fn open(viewer: &Viewer, session: &str, at: &str) -> TestResponse {
    viewer.app.get(at).cookie(SESSION_COOKIE, session).await
}

/// Each request the CDR got since `from`: its path, its purpose, its reason.
async fn sent(viewer: &Viewer, from: usize) -> Vec<(String, Option<String>, Option<String>)> {
    let requests = viewer
        .cdr
        .received_requests()
        .await
        .expect("the stub records its requests");
    requests
        .iter()
        .skip(from)
        .map(|request| {
            let named = |name: &str| {
                request
                    .headers
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            (
                request.url.path().to_owned(),
                named("x-example-purpose"),
                named("x-example-reason"),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_record_refused_without_a_care_relationship_asks_for_a_purpose_and_a_reason() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
    page.assert_inertia()
        .component("Record/Refused")
        .equals("offer.state", "state")
        .equals("offer.tried", false)
        .has_count("offer.purposes", 2)
        .equals("offer.purposes.1.code", "ETREAT");
}

#[tokio::test]
async fn a_refusal_no_reason_answers_offers_none() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_purposes(&viewer, LISTED).await;
    serve_policy(&viewer, "refused-consent-denied", &[]).await;
    open(&viewer, &session, &format!("/patients/{EHR}"))
        .await
        .assert_inertia()
        .component("Record/Refused")
        .equals("offer.state", "none");
}

#[tokio::test]
async fn a_cdr_that_takes_no_reason_offers_no_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_purposes(&viewer, r#"{"header":"x-example-purpose","codes":[]}"#).await;
    serve_policy(&viewer, "refused-reason-missing", &[]).await;
    open(&viewer, &session, &format!("/patients/{EHR}"))
        .await
        .assert_inertia()
        .equals("offer.state", "unavailable");
}

#[tokio::test]
async fn a_stated_reason_opens_the_record_and_travels_with_its_requests_alone() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    let stated = state(&viewer, &session, "TREAT", REASON).await;
    assert_eq!(stated.status(), StatusCode::SEE_OTHER);
    let before = sent(&viewer, 0).await.len();
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Summary")
        .equals("justification.purpose", "TREAT")
        .equals("justification.ends", viewer.clock.now() + 15 * 60);
    let requests = sent(&viewer, before).await;
    let (record, others): (Vec<_>, Vec<_>) = requests
        .into_iter()
        .partition(|(path, ..)| path.contains(EHR) || path.ends_with("/query/aql"));
    assert!(record.len() > 5, "the record is read");
    for (path, purpose, reason) in record {
        assert_eq!(purpose.as_deref(), Some("TREAT"), "{path}");
        assert_eq!(reason.as_deref(), Some(SENT), "{path}");
    }
    assert!(!others.is_empty(), "the page reads more than the record");
    for (path, purpose, reason) in others {
        assert_eq!((purpose, reason), (None, None), "{path}");
    }
}

#[tokio::test]
async fn an_emergency_is_a_purpose_the_user_chooses() {
    let (viewer, session) = under_a_policy(&["ETREAT"]).await;
    state(&viewer, &session, "ETREAT", REASON).await;
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    page.assert_ok();
    page.assert_inertia()
        .equals("justification.purpose", "ETREAT");
}

#[tokio::test]
async fn a_policy_that_admits_no_emergency_refuses_it_and_the_page_says_so() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    state(&viewer, &session, "ETREAT", REASON).await;
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
    page.assert_inertia()
        .component("Record/Refused")
        .equals("refusal", "refused-no-care-relationship")
        .equals("offer.tried", true);
}

#[tokio::test]
async fn a_reason_for_one_record_opens_no_other() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    state(&viewer, &session, "TREAT", REASON).await;
    let before = sent(&viewer, 0).await.len();
    let page = open(&viewer, &session, &format!("/patients/{OTHER}")).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
    page.assert_inertia().equals("offer.tried", false);
    for (path, purpose, reason) in sent(&viewer, before).await {
        assert_eq!((purpose, reason), (None, None), "{path}");
    }
}

#[tokio::test]
async fn the_access_ends_after_a_quarter_of_an_hour() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    state(&viewer, &session, "TREAT", REASON).await;
    viewer.clock.advance(15 * 60 - 1);
    open(&viewer, &session, &format!("/patients/{EHR}"))
        .await
        .assert_ok();
    viewer.clock.advance(1);
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
    page.assert_inertia().equals("offer.tried", false);
}

#[tokio::test]
async fn the_user_ends_the_access() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    state(&viewer, &session, "TREAT", REASON).await;
    viewer
        .app
        .delete(format!("/patients/{EHR}/justification"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/patients");
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_reason_or_a_purpose_the_cdr_would_not_take_is_refused() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    let long = "é".repeat(1001);
    for (purpose, reason, field) in [
        ("TREAT", "", "reason"),
        ("TREAT", "one\ntwo", "reason"),
        ("TREAT", long.as_str(), "reason"),
        ("", REASON, "purpose"),
        ("NOT-LISTED", REASON, "purpose"),
    ] {
        state(&viewer, &session, purpose, reason)
            .await
            .assert_invalid(&[field]);
    }
    let page = open(&viewer, &session, &format!("/patients/{EHR}")).await;
    page.assert_inertia().equals("offer.tried", false);
}

/// What a subscriber wrote.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the lines").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn the_reason_reaches_no_answer_no_cookie_and_no_log_line() {
    let (viewer, session) = under_a_policy(&["TREAT"]).await;
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_writer(move || writer.clone())
        .finish();
    let held = tracing::subscriber::set_default(subscriber);
    let answers = [
        state(&viewer, &session, "TREAT", REASON).await,
        open(&viewer, &session, &format!("/patients/{EHR}")).await,
        state(&viewer, &session, "ETREAT", REASON).await,
        open(&viewer, &session, &format!("/patients/{EHR}")).await,
    ];
    drop(held);
    let logged = String::from_utf8(lines.0.lock().expect("the lines").clone()).expect("text");
    assert!(!logged.is_empty(), "the requests are logged");
    for told in answers.iter().map(carried).chain([logged]) {
        for reason in [REASON, SENT, "Overdracht"] {
            assert!(!told.contains(reason), "the reason is told: {reason}");
        }
    }
}

#[tokio::test]
async fn a_purpose_chosen_in_the_preferences_is_declared_and_one_no_longer_listed_is_not() {
    for (chosen, declared) in [("ETREAT", Some("ETREAT")), ("RETIRED", None)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_purposes(&viewer, LISTED).await;
        viewer.serve_record().await.expect("the record's reads");
        let saved = viewer
            .app
            .put("/preferences")
            .form(BTreeMap::from([
                ("language", "en"),
                ("density", "comfortable"),
                ("dateFormat", "medium"),
                ("singleKeyShortcuts", "true"),
                ("purpose", chosen),
            ]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        let kept = saved
            .cookie("ferroehr_viewer_preferences")
            .expect("a preferences cookie");
        let before = sent(&viewer, 0).await.len();
        viewer
            .app
            .get(format!("/patients/{EHR}"))
            .cookie(SESSION_COOKIE, &session)
            .cookie("ferroehr_viewer_preferences", &kept)
            .await
            .assert_ok();
        let status = sent(&viewer, before)
            .await
            .into_iter()
            .find(|(path, ..)| *path == status_of(EHR))
            .expect("the record's status is read");
        assert_eq!(status.1.as_deref(), declared, "{chosen}");
        assert_eq!(status.2, None, "a chosen purpose states no reason");
    }
}
