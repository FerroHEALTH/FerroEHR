// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end tests of the FHIR R4 `read` of one `AuditEvent`
//! (`GET /fhir/r4/AuditEvent/{id}`) beside the ITI-81 search: every record
//! the search serves carries its id, the read answers that record, an
//! unknown id is a `404`, and the read is admin-only and recorded. No
//! openEHR spec governs this: IHE ITI TF-2 §3.81 names the search alone,
//! and the read is FHIR R4 `http.html#read`.

use axum::body::Body;
use ferroehr::system_log::event::EventActionCode;
use http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use crate::access_log_http::{SUBJECT, as_root, entries};
use crate::audit_iti81::{WINDOW, app, basic, body_json, get, seed};
use crate::common;
use crate::common::FHIR;

/// The resources of a searchset `bundle`, in its order.
fn resources(bundle: &Value) -> Vec<Value> {
    bundle["entry"]
        .as_array()
        .expect("the searchset has entries")
        .iter()
        .map(|entry| entry["resource"].clone())
        .collect()
}

/// Every record the search serves carries an id of its own, and the read of
/// that id answers the record as the search served it.
#[tokio::test]
async fn the_read_answers_the_record_the_search_names() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    seed(
        &store,
        "2026-07-12T09:00:00Z",
        EventActionCode::Create,
        "bob",
        Some("patient-2"),
    )
    .await;
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let served = resources(&body_json(resp).await);
    assert_eq!(served.len(), 2);
    let ids: Vec<&str> = served
        .iter()
        .map(|resource| resource["id"].as_str().expect("the record carries its id"))
        .collect();
    assert_ne!(ids[0], ids[1], "each record has an id of its own");
    for resource in &served {
        let id = resource["id"].as_str().expect("id");
        let resp = app
            .clone()
            .oneshot(get(&format!("/fhir/r4/AuditEvent/{id}"), &basic("root")))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK, "the read of {id}");
        assert_eq!(
            resp.headers()[http::header::CONTENT_TYPE],
            "application/fhir+json"
        );
        assert_eq!(&body_json(resp).await, resource, "the read of {id}");
    }
}

/// The id is stable: a second search serves each record under the id the
/// first gave it.
#[tokio::test]
async fn the_id_is_stable_for_the_record() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    let search = || async {
        let resp = app
            .clone()
            .oneshot(get(
                &format!("/fhir/r4/AuditEvent?{WINDOW}"),
                &basic("root"),
            ))
            .await
            .expect("resp");
        resources(&body_json(resp).await)[0]["id"].clone()
    };
    let first = search().await;
    seed(
        &store,
        "2026-07-11T08:00:00Z",
        EventActionCode::Read,
        "carol",
        Some("patient-3"),
    )
    .await;
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&agent=alice"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resources(&body_json(resp).await)[0]["id"], first);
}

/// An id no record carries, and one outside the form the search writes,
/// answer `404` as an `OperationOutcome` (FHIR R4 `http.html#read`).
#[tokio::test]
async fn an_unknown_id_answers_404() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    for id in [
        "system-999999",
        "access-log-999999",
        "system-01",
        "system-",
        "system-+1",
        "ledger-1",
        "1",
        "system-99999999999999999999",
    ] {
        let resp = app
            .clone()
            .oneshot(get(&format!("/fhir/r4/AuditEvent/{id}"), &basic("root")))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "the read of {id}");
        let outcome = body_json(resp).await;
        assert_eq!(outcome["resourceType"], "OperationOutcome", "{id}");
        assert_eq!(outcome["issue"][0]["code"], "not-found", "{id}");
    }
}

/// The read is admin-only, as the search: a clinician and a portal holding
/// the subject-scoped audit grant are refused `403`.
#[tokio::test]
async fn the_read_is_admin_only() {
    let (_pg, app, store) = app(true, true).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    let id = resources(&body_json(resp).await)[0]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    for caller in ["user", "portal"] {
        let resp = app
            .clone()
            .oneshot(get(&format!("/fhir/r4/AuditEvent/{id}"), &basic(caller)))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{caller}");
        assert_eq!(body_json(resp).await["resourceType"], "OperationOutcome");
    }
    let resp = app
        .oneshot(get(&format!("/fhir/r4/AuditEvent/{id}"), &basic("root")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
}

/// With the local store off the read answers `404`, as the search.
#[tokio::test]
async fn a_disabled_store_answers_404() {
    let (_pg, app, _store) = app(false, false).await;
    let resp = app
        .oneshot(get("/fhir/r4/AuditEvent/system-1", &basic("root")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(resp).await["resourceType"], "OperationOutcome");
}

/// A read of one record of the log writes an access-log entry naming the
/// read of the log (DICOM PS3.15 A.5.3.2).
#[tokio::test]
async fn the_read_writes_its_access_record() {
    let (_db, pool, app, _ehr) = common::audited_app(SUBJECT, "root").await;
    let (status, body) = common::send_body(
        &app,
        as_root(Request::get(format!("{FHIR}/AuditEvent?date=ge2026-01-01")))
            .body(Body::empty())
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ITI-81: {body}");
    let bundle: Value = serde_json::from_str(&body).expect("a searchset");
    let id = bundle["entry"][0]["resource"]["id"]
        .as_str()
        .expect("the record carries its id")
        .to_owned();
    let (status, body) = common::send_body(
        &app,
        as_root(Request::get(format!("{FHIR}/AuditEvent/{id}")))
            .body(Body::empty())
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the read: {body}");
    let read = entries(&pool, 1, |s| s.content.contains("audit_event_read")).await;
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0].action.as_deref(), Some("R"));
}
