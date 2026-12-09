// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The admin existence check end to end over the assembled router (#7367):
//! an existing, a deleted and an unknown EHR told apart, the deletion named by
//! its instant and the request id of its access records, no record content,
//! the refusal of a caller without the `__ferroehr.ehr_existence` scope, and
//! one access record per call. No openEHR spec governs it: our own design.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::caller_kinds_http::{audience, bearer, machines};
use crate::common;
use crate::common::BASE;

/// The machines issuer of the privacy function's client.
const MACHINES: &str = "https://existence.machines.example";

/// An audited app with the Basic administrator `root`, who holds the product
/// scope, and the machines issuer of the clients.
async fn app() -> (testkit::TestDb, PgPool, Router) {
    let (db, pool) = common::migrated_pool().await;
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_audit(sender)
        .with_audit_store(AuditStore::new(pool.clone()));
    let mut config = common::api_config(true);
    common::with_basic_users(&mut config, &svc, &pool, &[("root", &[])]).await;
    common::add_issuer(&mut config, machines(MACHINES));
    let app = common::build_full(config, Arc::new(svc), None, Observability::default()).await;
    (db, pool, app)
}

/// The credential of `user`: the Basic administrator `root`, or an app-only
/// token of the client `user` holding the scope `scope`.
fn credential(user: &str, scope: &str) -> String {
    if user == "root" {
        return common::basic_credential(user);
    }
    bearer(
        MACHINES,
        &audience(MACHINES),
        &json!({ "sub": user, "client_id": user, "scope": scope }),
    )
}

/// Sends `method uri` with `credential`; the status, headers and body.
async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    credential: &str,
) -> (StatusCode, header::HeaderMap, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, credential)
        .header(header::ACCEPT, "application/json")
        .body(Body::empty())
        .unwrap();
    common::send(app, req).await
}

/// The check of `ids` as the privacy client.
fn check(ids: &[&str]) -> String {
    let query: Vec<String> = ids.iter().map(|id| format!("ehr_id={id}")).collect();
    common::full(&format!("/admin/ehr-existence?{}", query.join("&")))
}

/// The privacy client's credential.
fn privacy() -> String {
    credential("privacy", "__ferroehr.ehr_existence")
}

/// Creates an EHR as the administrator; its id.
async fn create_ehr(app: &Router) -> String {
    let (status, headers, body) =
        send(app, "POST", &format!("{BASE}/ehr"), &credential("root", "")).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let location = headers
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("the created EHR's location");
    location.rsplit('/').next().expect("an EHR id").to_owned()
}

#[tokio::test]
async fn the_check_tells_existing_deleted_and_unknown_apart_without_content() {
    let (_db, _pool, app) = app().await;
    let kept = create_ehr(&app).await;
    let gone = create_ehr(&app).await;
    let (status, headers, body) = send(
        &app,
        "DELETE",
        &format!("{BASE}/admin/ehr/{gone}"),
        &credential("root", ""),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the delete: {body}");
    let request_id = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("the delete's request id")
        .to_owned();
    let unknown = uuid::Uuid::now_v7().to_string();

    let (status, _, body) = send(&app, "GET", &check(&[&kept, &gone, &unknown]), &privacy()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("json");
    let ehrs = answer["ehrs"].as_array().expect("the entries");
    assert_eq!(ehrs.len(), 3, "{answer}");
    assert_eq!(ehrs[0], json!({ "ehr_id": kept, "status": "exists" }));
    assert_eq!(ehrs[2], json!({ "ehr_id": unknown, "status": "unknown" }));
    assert_eq!(ehrs[1]["ehr_id"], json!(gone));
    assert_eq!(ehrs[1]["status"], "deleted");
    assert_eq!(ehrs[1]["audit_reference"], json!(request_id));
    assert!(ehrs[1]["deleted_at"].is_string(), "{answer}");
    let mut members: Vec<&str> = ehrs[1]
        .as_object()
        .expect("an entry")
        .keys()
        .map(String::as_str)
        .collect();
    members.sort_unstable();
    assert_eq!(
        members,
        ["audit_reference", "deleted_at", "ehr_id", "status"],
        "an entry carries no record content"
    );
    assert_eq!(
        answer.as_object().map(serde_json::Map::len),
        Some(1),
        "{answer}"
    );
}

#[tokio::test]
async fn the_check_needs_the_existence_scope() {
    let (_db, _pool, app) = app().await;
    let id = uuid::Uuid::now_v7().to_string();
    for (name, credential) in [
        ("the product scope", credential("root", "")),
        (
            "the outbox scope",
            credential("bridge", "__ferroehr.outbox"),
        ),
        ("no scope", credential("nobody", "openid")),
    ] {
        let (status, _, body) = send(&app, "GET", &check(&[&id]), &credential).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {body}");
    }
    let (status, _, body) = send(
        &app,
        "GET",
        &common::full("/admin/report/contribution/count"),
        &privacy(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the existence scope reaches no other admin route: {body}"
    );
    let (status, _, body) = send(&app, "GET", &check(&["not-an-id"]), &privacy()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn every_check_is_one_access_record() {
    let (_db, pool, app) = app().await;
    let id = uuid::Uuid::now_v7().to_string();
    for _ in 0..2 {
        let (status, _, body) = send(&app, "GET", &check(&[&id, &id]), &privacy()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let records: Vec<(Option<String>, String)> = sqlx::query_as(
            "SELECT principal, action FROM audit.access_trail \
             WHERE operation = 'admin_ehr_existence' ORDER BY chain_seq",
        )
        .fetch_all(&pool)
        .await
        .expect("read the trail");
        if records.len() >= 2 {
            assert_eq!(records.len(), 2, "one record per call: {records:?}");
            for (principal, action) in &records {
                assert_eq!(principal.as_deref(), Some("privacy"));
                assert_eq!(action, "R");
            }
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {} of 2 records landed",
            records.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
