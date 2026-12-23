// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit search by `POST` (`POST /fhir/r4/AuditEvent/_search`): the
//! search of the ITI-81 `GET`, its parameters in the body, so that a patient
//! stays out of the request line. No openEHR spec governs this: the route is
//! FHIR R4's (`http.html#search`), "exactly the same semantics as the
//! equivalent GET command".

use axum::body::Body;
use ferroehr::system_log::event::EventActionCode;
use ferroehr::system_log::store::AuditStore;
use http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;
use tracing_subscriber::prelude::*;

use crate::access_log_http::{SUBJECT, as_root, entries};
use crate::audit_iti81::{WINDOW, app, basic, body_json, get, seed};
use crate::common::{self, FHIR};
use crate::subject_query_privacy::Everything;

const FORM: &str = "application/x-www-form-urlencoded";

/// The search with `query` in the address and `form` in the body.
fn post(query: &str, form: &str, auth: &str) -> Request<Body> {
    let mark = if query.is_empty() { "" } else { "?" };
    common::req(
        "POST",
        common::full(&format!("/fhir/r4/AuditEvent/_search{mark}{query}")),
    )
    .auth(auth)
    .header("content-type", FORM)
    .body(form.to_owned())
    .build()
}

/// Two reads about `patient-1` and a create about `patient-2`.
async fn seed_three(store: &AuditStore) {
    for (at, action, principal, patient) in [
        (
            "2026-07-10T08:00:00Z",
            EventActionCode::Read,
            "alice",
            "patient-1",
        ),
        (
            "2026-07-12T09:00:00Z",
            EventActionCode::Create,
            "bob",
            "patient-2",
        ),
        (
            "2026-07-14T10:00:00Z",
            EventActionCode::Read,
            "bob",
            "patient-1",
        ),
    ] {
        seed(store, at, action, principal, Some(patient)).await;
    }
}

async fn answer(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(request).await.expect("response");
    let status = resp.status();
    assert_eq!(
        resp.headers()["content-type"],
        "application/fhir+json",
        "every answer of the route is FHIR"
    );
    (status, body_json(resp).await)
}

/// The parameters mean the same in the body, in the address and spread over
/// both: the whole Bundle is the one the `GET` answers.
#[tokio::test]
async fn the_post_answers_the_bundle_of_the_get() {
    let (_pg, app, store) = app(true, false).await;
    seed_three(&store).await;
    let whole = format!("{WINDOW}&patient=patient-1&_count=1&_total=accurate");
    let (status, expected) = answer(
        &app,
        get(&format!("/fhir/r4/AuditEvent?{whole}"), &basic("root")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{expected}");
    assert_eq!(expected["total"], 2, "{expected}");
    let rest = "patient=patient-1&_count=1&_total=accurate";
    for (query, form) in [("", whole.as_str()), (whole.as_str(), ""), (WINDOW, rest)] {
        let (status, bundle) = answer(&app, post(query, form, &basic("root"))).await;
        assert_eq!(status, StatusCode::OK, "`{query}` + `{form}`: {bundle}");
        assert_eq!(bundle, expected, "`{query}` + `{form}`");
    }
}

/// A parameter in both places is repeated: a record must match both, as with
/// a `GET` that repeats it.
#[tokio::test]
async fn a_parameter_in_both_places_is_repeated() {
    let (_pg, app, store) = app(true, false).await;
    seed_three(&store).await;
    let (status, bundle) = answer(
        &app,
        post(
            "date=ge2026-07-11",
            "date=le2026-07-13&_total=accurate",
            &basic("root"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    assert_eq!(bundle["total"], 1, "{bundle}");
    assert_eq!(bundle["entry"][0]["resource"]["action"], "C", "{bundle}");
}

#[tokio::test]
async fn a_body_of_another_media_type_is_refused() {
    let (_pg, app, _store) = app(true, false).await;
    for media in [Some("application/json"), Some("text/plain"), None] {
        let request = common::req("POST", common::full("/fhir/r4/AuditEvent/_search"))
            .auth(basic("root"))
            .body(WINDOW);
        let request = match media {
            Some(media) => request.header("content-type", media),
            None => request,
        };
        let (status, outcome) = answer(&app, request.build()).await;
        assert_eq!(
            status,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{media:?}: {outcome}"
        );
        assert_eq!(outcome["resourceType"], "OperationOutcome", "{media:?}");
    }
}

/// The media type is compared without its parameters and its case.
#[tokio::test]
async fn a_form_with_a_charset_is_read() {
    let (_pg, app, _store) = app(true, false).await;
    let request = common::req("POST", common::full("/fhir/r4/AuditEvent/_search"))
        .auth(basic("root"))
        .header(
            "content-type",
            "Application/X-WWW-Form-Urlencoded; charset=UTF-8",
        )
        .body(WINDOW)
        .build();
    let (status, bundle) = answer(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
}

#[tokio::test]
async fn a_body_that_is_no_form_is_refused() {
    let (_pg, app, _store) = app(true, false).await;
    for form in [
        "date=ge2026-07-01&agent=a b",
        "date=ge2026-07-01#x",
        "date=ge2026-07-01&agent=\u{e9}",
    ] {
        let (status, outcome) = answer(&app, post("", form, &basic("root"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "`{form}`: {outcome}");
        assert_eq!(outcome["issue"][0]["code"], "invalid", "`{form}`");
    }
}

/// A search with no `date` is refused as the `GET` refuses it.
#[tokio::test]
async fn a_search_without_a_date_is_refused_as_the_get_refuses_it() {
    let (_pg, app, _store) = app(true, false).await;
    let refused = answer(
        &app,
        get("/fhir/r4/AuditEvent?patient=patient-1", &basic("root")),
    )
    .await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);
    for form in ["patient=patient-1", ""] {
        assert_eq!(
            answer(&app, post("", form, &basic("root"))).await,
            refused,
            "`{form}`"
        );
    }
}

/// The access rules of the `GET`: the admin role reads every record, and a
/// caller with neither it nor the grant is refused before its body is judged.
#[tokio::test]
async fn a_caller_without_the_admin_role_is_refused() {
    let (_pg, app, store) = app(true, true).await;
    seed_three(&store).await;
    for form in [WINDOW, "patient=patient-1", "no form"] {
        let (status, outcome) = answer(&app, post("", form, &basic("user"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "`{form}`: {outcome}");
    }
    let (status, bundle) = answer(
        &app,
        post("", &format!("{WINDOW}&_total=accurate"), &basic("root")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    assert_eq!(bundle["total"], 3, "{bundle}");
}

/// A `read_subject_audit` grant reads one subject's records, wherever the
/// `patient` stands, and a patient in each place is two.
#[tokio::test]
async fn a_subject_audit_grant_holds_wherever_the_patient_stands() {
    let (_pg, app, store) = app(true, true).await;
    seed_three(&store).await;
    let one = format!("{WINDOW}&patient=patient-1&_total=accurate");
    let rest = format!("{WINDOW}&_total=accurate");
    for (query, form) in [("", one.as_str()), ("patient=patient-1", rest.as_str())] {
        let (status, bundle) = answer(&app, post(query, form, &basic("portal"))).await;
        assert_eq!(status, StatusCode::OK, "`{query}` + `{form}`: {bundle}");
        assert_eq!(bundle["total"], 2, "`{query}` + `{form}`: {bundle}");
    }
    for (query, form) in [
        ("", rest.as_str()),
        ("patient=patient-2", one.as_str()),
        ("patient=patient-1", one.as_str()),
    ] {
        let (status, outcome) = answer(&app, post(query, form, &basic("portal"))).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "`{query}` + `{form}`: {outcome}"
        );
    }
}

/// The access record of the `POST` is the one of the `GET`: the same
/// operation, action and content, the search named by the same digest.
#[tokio::test]
async fn the_post_writes_the_access_record_of_the_get() {
    let (_db, pool, app, _ehr) = common::audited_app(SUBJECT, "root").await;
    let query = format!("date=ge2026-01-01&patient={SUBJECT}");
    let (status, body) = common::send_body(
        &app,
        as_root(Request::get(format!("{FHIR}/AuditEvent?{query}")))
            .body(Body::empty())
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "GET: {body}");
    entries(&pool, 1, |s| s.content.contains("audit_event_search")).await;
    let (status, body) = common::send_body(
        &app,
        as_root(Request::post(format!("{FHIR}/AuditEvent/_search")))
            .header("content-type", FORM)
            .body(Body::from(query))
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "POST: {body}");
    let read = entries(&pool, 2, |s| s.content.contains("audit_event_search")).await;
    assert_eq!(read.len(), 2, "{read:?}");
    for entry in &read {
        assert_eq!(entry.action.as_deref(), Some("R"));
        assert!(!entry.content.contains(SUBJECT), "{}", entry.content);
    }
    let digests: Vec<&str> = read
        .iter()
        .map(|entry| {
            entry
                .content
                .split(|c: char| !c.is_ascii_hexdigit())
                .find(|run| run.len() == 64)
                .expect("the search is named by its digest")
        })
        .collect();
    assert_eq!(digests[0], digests[1], "one search, one digest");
}

/// No parameter of the body reaches a span or a log line, of a search that is
/// served and of one that is refused.
#[tokio::test]
async fn no_parameter_of_the_body_is_logged() {
    /// An invented patient number that fails the BSN eleven-test, so it is no one's.
    const PATIENT: &str = "111222334";
    let everything = Everything::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(everything.clone()));
    let (_pg, app, _store) = app(true, false).await;
    everything.lines.lock().expect("lock").clear();
    for (form, expected) in [
        (format!("{WINDOW}&patient={PATIENT}"), StatusCode::OK),
        (format!("patient={PATIENT}"), StatusCode::BAD_REQUEST),
        (
            format!("{WINDOW}&patient={PATIENT} "),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, _) = answer(&app, post("", &form, &basic("root"))).await;
        assert_eq!(status, expected);
    }
    let lines = everything.lines.lock().expect("lock");
    assert!(
        lines.iter().any(|line| line.starts_with("span ")),
        "the subscriber saw the request spans"
    );
    for line in lines.iter() {
        assert!(!line.contains(PATIENT), "a parameter was logged: {line}");
    }
}
