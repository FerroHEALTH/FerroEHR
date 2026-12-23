// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record held from disposal over a `wiremock` CDR.
//!
//! The register takes the retention facts whole, so a hold and a lift send the jurisdiction and the
//! anchor back as they were read.

#![expect(
    clippy::disallowed_types,
    reason = "the body of a write is compared as JSON, member by member"
)]

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The CDR's path of the retention facts.
const ANCHOR: &str = "/ferroehr/rest/extensions/v1/admin/retention/anchor";

/// Answers the read of the retention facts with `anchor`.
async fn records(viewer: &Viewer, anchor: Value) {
    Mock::given(method("GET"))
        .and(path(ANCHOR))
        .and(query_param("ehr_id", EHR))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "anchor": anchor })))
        .mount(&viewer.cdr)
        .await;
}

/// Answers each of `times` writes of the retention facts with `status`.
async fn answers(viewer: &Viewer, status: u16, times: u64) {
    Mock::given(method("PUT"))
        .and(path(ANCHOR))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(status))
        .expect(times)
        .mount(&viewer.cdr)
        .await;
}

/// The facts the viewer wrote, once.
async fn written(viewer: &Viewer) -> Value {
    let requests = viewer.cdr.received_requests().await.expect("the requests");
    let mut writes = requests
        .iter()
        .filter(|request| request.method.as_str() == "PUT" && request.url.path() == ANCHOR);
    let write = writes.next().expect("a write");
    assert!(writes.next().is_none(), "one write");
    write.body_json().expect("a JSON body")
}

/// Posts `form` to `route` of the record's legal marks.
async fn post(viewer: &Viewer, session: &str, route: &str, form: &[(&str, &str)]) -> TestResponse {
    let page = format!("/patients/{EHR}/legal-marks");
    viewer
        .app
        .post(format!("{page}/{route}"))
        .header("referer", format!("http://localhost{page}"))
        .form(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn a_hold_keeps_the_jurisdiction_and_the_anchor() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let anchored = "2026-12-18T09:50:00Z";
    records(
        &viewer,
        json!({"jurisdiction": "CH", "anchored_at": anchored, "hold_at": null, "hold_ground": null}),
    )
    .await;
    answers(&viewer, 204, 1).await;
    let form = [("ground", " Legal claim pending "), ("jurisdiction", "NL")];
    post(&viewer, &session, "disposal-hold", &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
    let mut body = written(&viewer).await;
    let held = body["hold_at"].take();
    let held: jiff::Timestamp = held
        .as_str()
        .and_then(|at| at.parse().ok())
        .expect("an instant");
    assert!(held <= jiff::Timestamp::now(), "{held}");
    assert_eq!(
        body,
        json!({
            "ehr_id": EHR,
            "jurisdiction": "CH",
            "anchored_at": anchored,
            "hold_at": null,
            "hold_ground": "Legal claim pending",
        })
    );
}

#[tokio::test]
async fn a_hold_of_a_record_without_facts_names_its_jurisdiction() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    records(&viewer, Value::Null).await;
    answers(&viewer, 204, 1).await;
    post(
        &viewer,
        &session,
        "disposal-hold",
        &[("ground", "Legal claim pending"), ("jurisdiction", "")],
    )
    .await
    .assert_invalid_messages(&[("jurisdiction", "jurisdiction")]);
    post(
        &viewer,
        &session,
        "disposal-hold",
        &[("ground", "Legal claim pending"), ("jurisdiction", "NL")],
    )
    .await
    .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
    let body = written(&viewer).await;
    assert_eq!(body["jurisdiction"], "NL");
    assert!(body.get("anchored_at").is_none(), "{body}");
}

#[tokio::test]
async fn a_hold_needs_a_ground_and_stands_once() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    records(
        &viewer,
        json!({
            "jurisdiction": "NL",
            "anchored_at": null,
            "hold_at": "2026-12-01T08:00:00Z",
            "hold_ground": "An earlier claim",
        }),
    )
    .await;
    answers(&viewer, 204, 0).await;
    let long = "a".repeat(501);
    for ground in ["", "   ", long.as_str()] {
        post(&viewer, &session, "disposal-hold", &[("ground", ground)])
            .await
            .assert_invalid_messages(&[("ground", "ground")]);
    }
    post(
        &viewer,
        &session,
        "disposal-hold",
        &[("ground", "Legal claim pending")],
    )
    .await
    .assert_invalid_messages(&[("held", "held")]);
}

#[tokio::test]
async fn a_lift_keeps_the_facts_and_clears_the_hold() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let anchored = "2026-12-18T09:50:00Z";
    records(
        &viewer,
        json!({
            "jurisdiction": "CH",
            "anchored_at": anchored,
            "hold_at": "2026-12-01T08:00:00Z",
            "hold_ground": "Legal claim pending",
        }),
    )
    .await;
    answers(&viewer, 204, 1).await;
    post(&viewer, &session, "disposal-hold/lift", &[])
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
    assert_eq!(
        written(&viewer).await,
        json!({"ehr_id": EHR, "jurisdiction": "CH", "anchored_at": anchored})
    );
}

#[tokio::test]
async fn a_refusal_comes_back_with_its_status_and_writes_nothing_else() {
    for (route, form) in [
        ("disposal-hold", &[("ground", "Legal claim pending")][..]),
        ("disposal-hold/lift", &[][..]),
    ] {
        for (status, code) in [
            (403, "forbidden:403"),
            (404, "refused:404"),
            (405, "refused:405"),
        ] {
            let viewer = Viewer::start().await.expect("the viewer starts");
            let (session, _) = viewer.sign_in().await.expect("the user signs in");
            Mock::given(method("GET"))
                .and(path(ANCHOR))
                .respond_with(ResponseTemplate::new(status))
                .mount(&viewer.cdr)
                .await;
            answers(&viewer, 204, 0).await;
            post(&viewer, &session, route, form)
                .await
                .assert_invalid_messages(&[("cdr", code)]);

            let viewer = Viewer::start().await.expect("the viewer starts");
            let (session, _) = viewer.sign_in().await.expect("the user signs in");
            records(&viewer, json!({"jurisdiction": "NL", "anchored_at": null, "hold_at": null, "hold_ground": null})).await;
            answers(&viewer, status, 1).await;
            post(&viewer, &session, route, form)
                .await
                .assert_invalid_messages(&[("cdr", code)]);
        }
    }
}
