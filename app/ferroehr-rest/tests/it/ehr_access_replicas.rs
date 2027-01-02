// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_ACCESS` settings across the replicas of one deployment (#5509).
//!
//! Every change to an EHR's access settings is a version committed in a
//! contribution (RM ehr `org.openehr.rm.ehr.ehr_access.adoc`; RM common
//! change control), and each replica holds a copy of the settings it decides
//! by. The tests assert that a commit on one replica decides the next request
//! on another once its notification arrives; that before it arrives the other
//! replica never admits a read or a write under the settings it held, since
//! each read compares the revision of the settings and the subject it was
//! judged on with the rows it reads (#5589); that a replica whose listener is down reads the settings on every
//! request, so a change it was never notified of decides its next request;
//! and that a settings store that cannot answer is `503`. No openEHR spec
//! governs the copy: our own design.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::rest::ApiConfig;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::policy_register::listen::Listeners;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;

const EHR_ID: &str = "5d1e8f0a-6b2c-4d3e-8f9a-0b1c2d3e4f5a";

/// The Basic users: two granted no role and the administrator.
const USERS: &[(&str, &[&str])] = &[("bob", &[]), ("carol", &[]), ("root", &["ADMIN"])];

/// One replica of a deployment over `pool`, its `EHR_ACCESS` listener
/// connected when `listening`.
async fn replica(pool: &PgPool, listening: bool) -> (Arc<FerroEhrService>, Router) {
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
            .with_binding_mapping(
                ferroehr::party_binding::BindingMapping::default().with_admin_role("ADMIN"),
            ),
    );
    common::grant_basic_users(&svc, pool, USERS).await;
    if listening {
        Listeners::on(
            (*pool.connect_options()).clone(),
            &[Arc::clone(svc.ehr_access_listened())],
        )
        .spawn();
        wait_until(
            || svc.ehr_access_listened().is_listening(),
            "the listener connects",
        )
        .await;
    }
    let mut config = AppConfig {
        server: common::server(),
        api: ApiConfig {
            openapi_ui: ferroehr::config::management::AccessLevel::Off,
            ..Default::default()
        },
        ..Default::default()
    };
    common::basic_users(&mut config, USERS);
    config.auth.shared.enabled = true;
    let app = common::build_full(config, Arc::clone(&svc), None, Observability::default()).await;
    (svc, app)
}

/// Waits until `holds`, at most ten seconds, naming `what` on a timeout.
pub(crate) async fn wait_until(holds: impl Fn() -> bool, what: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !holds() {
        assert!(std::time::Instant::now() < deadline, "{what}: timed out");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The EHR, created through `svc`, with settings restricted to `bob` as its
/// gate-keeper.
async fn restricted_to_bob(svc: &FerroEhrService, app: &Router, pool: &PgPool) -> Value {
    let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
    Box::pin(svc.create_ehr_with_id_meta(ehr_id, WriteRequest::new(None)))
        .await
        .expect("create the EHR");
    let ehr =
        openehr_its::json::to_canonical_value(&svc.ehr_read(ehr_id).await.expect("the EHR").body);
    let bob = common::basic_person(pool, "bob").await;
    commit(app, &ehr, &common::access_settings("restricted", &[bob]), 1).await;
    ehr
}

/// Commits `settings` over the `EHR_ACCESS` version `preceding` of `ehr`, as
/// the administrator through `app`.
async fn commit(app: &Router, ehr: &Value, settings: &Value, preceding: u32) {
    let access_vo = ehr["ehr_access"]["id"]["value"]
        .as_str()
        .expect("EHR.ehr_access.id.value");
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": code } })
    };
    let committer = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": DEFAULT_SYSTEM_ID, "id": "root" }] });
    let contribution = json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": { "change_type": coded("251", "modification"), "committer": committer },
            "lifecycle_state": coded("532", "complete"),
            "preceding_version_uid": {
                "value": format!("{access_vo}::{DEFAULT_SYSTEM_ID}::{preceding}")
            },
            "data": {
                "_type": "EHR_ACCESS",
                "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID",
                                      "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
                    "rm_version": "1.2.0"
                },
                "name": { "_type": "DV_TEXT", "value": "EHR Access" },
                "settings": settings
            }
        }],
        "audit": { "change_type": coded("251", "modification"), "committer": committer }
    });
    let (code, _headers, body) = common::send(
        app,
        request(&format!("/ehr/{EHR_ID}/contribution"), "root")
            .method("POST")
            .body(Body::from(contribution.to_string()))
            .expect("a request"),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "the settings commit: {body}");
}

/// A request builder for `path` as the Basic user `user`.
fn request(path: &str, user: &str) -> http::request::Builder {
    Request::builder()
        .uri(common::full(path))
        .header("content-type", "application/json")
        .header("authorization", common::basic_credential(user))
}

/// The status of `bob`'s read of the EHR through `app`.
async fn bob_reads(app: &Router) -> StatusCode {
    common::send_status(
        app,
        request(&format!("/ehr/{EHR_ID}"), "bob")
            .body(Body::empty())
            .expect("a request"),
    )
    .await
}

/// A gate-keeper revoked on one replica is refused on the other at its next
/// request after the commit's notification, though the other held the
/// settings that admitted him.
#[tokio::test]
async fn a_revoked_gate_keeper_is_refused_on_the_next_request_of_another_replica() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, writer) = replica(&pool, true).await;
    let (b, reader) = replica(&pool, true).await;
    let ehr = restricted_to_bob(&a, &writer, &pool).await;
    assert_eq!(
        bob_reads(&reader).await,
        StatusCode::OK,
        "the gate-keeper reads the EHR on the other replica"
    );
    let seen = b.ehr_access_listened().notifications();
    let carol = common::basic_person(&pool, "carol").await;
    commit(
        &writer,
        &ehr,
        &common::access_settings("restricted", &[carol]),
        2,
    )
    .await;
    assert!(
        b.ehr_access_listened()
            .notified_after(seen, Duration::from_secs(10))
            .await,
        "the commit's notification reaches the other replica"
    );
    assert_eq!(
        bob_reads(&reader).await,
        StatusCode::FORBIDDEN,
        "the revoked gate-keeper is refused on the other replica's next request"
    );
    assert_eq!(
        bob_reads(&writer).await,
        StatusCode::FORBIDDEN,
        "and on the committing replica"
    );
}

/// A term of the access control groups.
fn term(code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID",
                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                "code_string": code } })
}

/// An `access effect`: a code of HL7 FHIR `HL7_ConsentProvisionType`.
fn provision(code: &str) -> Value {
    let mut value = term(code);
    value["defining_code"]["terminology_id"]["value"] = serde_json::json!(
        openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
    );
    value
}

/// Settings of the default `default` holding `directives`.
fn settings_with(default: &str, directives: Vec<Value>) -> Value {
    let mut settings = common::access_settings(default, &[]);
    if !directives.is_empty() {
        settings["directives"] = Value::Array(directives);
    }
    settings
}

/// A consent that permits every access service every operation.
fn consent() -> Value {
    json!({
        "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": "consent" },
        "archetype_node_id": "at0001",
        "kind": term("consent"),
        "effect": provision("permit"),
        "emergency_override": false,
        "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term("access_service") }]
    })
}

/// Stops the notifications of a change to any EHR's settings, as the database
/// owner: the state of a replica whose notification has not arrived yet.
pub(crate) async fn unnotified(pool: &PgPool) {
    sqlx::raw_sql(
        "ALTER TABLE clinical.access_settings DISABLE TRIGGER tg_access_settings_notify; \
         ALTER TABLE clinical.access_class DISABLE TRIGGER tg_access_class_notify",
    )
    .execute(pool)
    .await
    .expect("the notification triggers are disabled");
}

/// The status of `bob`'s request `method` `path` through `app`, with `body`
/// and `if_match` when given.
async fn bob_sends(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<&Value>,
    if_match: Option<&str>,
) -> (StatusCode, http::HeaderMap, Value) {
    let mut builder = request(&format!("/ehr/{EHR_ID}{path}"), "bob").method(method);
    if let Some(tag) = if_match {
        builder = builder.header("if-match", tag);
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let (code, headers, body) = common::send(app, builder.body(body).expect("a request")).await;
    let body = serde_json::from_str(&body).unwrap_or(Value::Null);
    (code, headers, body)
}

/// A restriction, an opt-out and a withdrawn consent committed on one
/// replica decide the other replica's next read and write before the
/// commit's notification reaches it: the other replica judged the EHR on
/// the settings it held, each read finds a newer revision of the settings
/// row and refuses, and the next request reads the row. `bob` holds the
/// `access_service` grant, which every one of the three binds (EHDS Art. 8
/// and 10).
#[tokio::test]
async fn a_change_before_its_notification_is_never_admitted_on_another_replica() {
    let cases = [
        (
            "an opt-out",
            settings_with("open", Vec::new()),
            settings_with("open", vec![common::access_directive("opt_out", &[])]),
        ),
        (
            "a restriction",
            settings_with("open", Vec::new()),
            settings_with("open", vec![common::access_directive("restriction", &[])]),
        ),
        (
            "a withdrawn consent",
            settings_with("consent_required", vec![consent()]),
            settings_with("consent_required", Vec::new()),
        ),
    ];
    for (change, before, after) in cases {
        let (_db, pool) = common::migrated_pool().await;
        let (a, writer) = replica(&pool, true).await;
        let (b, reader) = replica(&pool, true).await;
        common::grant_to(&a, &pool, "bob", Operation::AccessService).await;
        common::allowing(&b, &[Operation::AccessService]);
        let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
        Box::pin(a.create_ehr_with_id_meta(ehr_id, WriteRequest::new(None)))
            .await
            .expect("create the EHR");
        let ehr =
            openehr_its::json::to_canonical_value(&a.ehr_read(ehr_id).await.expect("the EHR").body);
        commit(&writer, &ehr, &before, 1).await;
        wait_until(
            || b.ehr_access_listened().notifications() > 0,
            "the first settings reach the other replica",
        )
        .await;
        let (code, headers, status) = bob_sends(&reader, "GET", "/ehr_status", None, None).await;
        assert_eq!(code, StatusCode::OK, "{change}: bob reads before: {status}");
        let etag = |headers: &http::HeaderMap| {
            headers
                .get("etag")
                .and_then(|tag| tag.to_str().ok())
                .expect("the status ETag")
                .to_owned()
        };
        let (code, headers, written) = bob_sends(
            &reader,
            "PUT",
            "/ehr_status",
            Some(&status),
            Some(&etag(&headers)),
        )
        .await;
        assert!(
            code.is_success(),
            "{change}: bob writes before: {code} {written}"
        );
        let etag = etag(&headers);
        assert_eq!(bob_reads(&reader).await, StatusCode::OK, "{change}");

        unnotified(&pool).await;
        let seen = b.ehr_access_listened().notifications();
        commit(&writer, &ehr, &after, 2).await;
        for (what, path) in [("the EHR", ""), ("its status", "/ehr_status")] {
            let (code, _, body) = bob_sends(&reader, "GET", path, None, None).await;
            assert!(
                !code.is_success(),
                "{change}: the other replica admits no read of {what}: {code} {body}"
            );
        }
        let (code, _, body) =
            bob_sends(&reader, "PUT", "/ehr_status", Some(&status), Some(&etag)).await;
        assert!(
            !code.is_success(),
            "{change}: the other replica admits no write: {code} {body}"
        );
        assert_eq!(
            b.ehr_access_listened().notifications(),
            seen,
            "{change}: the other replica was never notified"
        );
        let (code, _, _) = bob_sends(&reader, "GET", "/ehr_status", None, None).await;
        assert!(
            matches!(code, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{change}: the next request reads the settings in force: {code}"
        );
        assert!(b.ehr_access_listened().is_listening(), "{change}");
    }
}

/// A gate-keeper revoked before the commit's notification reaches the other replica is told
/// nothing there of the whole record by a query that names it: the row that tells it carries
/// the revision of the settings in force, and the query is judged on that one (#8896).
#[tokio::test]
async fn a_query_tells_a_revoked_gate_keeper_nothing_before_the_notification() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, writer) = replica(&pool, true).await;
    let (b, reader) = replica(&pool, true).await;
    let ehr = restricted_to_bob(&a, &writer, &pool).await;
    sqlx::query("UPDATE clinical.ehr SET archived_at = '2026-12-30T22:15:00Z'")
        .execute(&pool)
        .await
        .expect("the record is marked archived");
    let told = async || {
        let asked = request(
            &format!("/query/aql?q=SELECT%20e/ehr_id/value%20FROM%20EHR%20e&ehr_id={EHR_ID}"),
            "bob",
        );
        let (code, headers, body) =
            common::send(&reader, asked.body(Body::empty()).expect("a request")).await;
        (code, headers.contains_key("ferroehr-notices"), body)
    };
    let (code, notices, body) = told().await;
    assert_eq!(code, StatusCode::OK, "the gate-keeper asks: {body}");
    assert!(notices, "the gate-keeper is told: {body}");

    unnotified(&pool).await;
    let seen = b.ehr_access_listened().notifications();
    let carol = common::basic_person(&pool, "carol").await;
    let settings = common::access_settings("restricted", &[carol]);
    commit(&writer, &ehr, &settings, 2).await;
    let (code, notices, body) = told().await;
    assert!(
        !notices,
        "the revoked gate-keeper is told nothing: {code} {body}"
    );
    assert_eq!(
        b.ehr_access_listened().notifications(),
        seen,
        "the other replica was never notified"
    );
}

/// A change of the EHR's subject, whose care relationships the decision
/// reads, decides the other replica's next read before its notification
/// arrives: the read finds the subject in force differ from the one the
/// verdict was judged on and refuses, and the next request is judged on the
/// new subject. The subject is moved in the row as the database owner, as a
/// committed status leaves it, with no notification sent.
#[tokio::test]
async fn a_changed_subject_before_its_notification_is_never_admitted_on_another_replica() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, writer) = replica(&pool, true).await;
    let (b, reader) = replica(&pool, true).await;
    common::grant_to(&a, &pool, "bob", Operation::AccessService).await;
    common::allowing(&b, &[Operation::AccessService]);
    let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
    Box::pin(a.create_ehr_with_id_meta(ehr_id, WriteRequest::new(None)))
        .await
        .expect("create the EHR");
    let ehr =
        openehr_its::json::to_canonical_value(&a.ehr_read(ehr_id).await.expect("the EHR").body);
    commit(&writer, &ehr, &settings_with("open", Vec::new()), 1).await;
    wait_until(
        || b.ehr_access_listened().notifications() > 0,
        "the settings reach the other replica",
    )
    .await;
    let (code, _, status) = bob_sends(&reader, "GET", "/ehr_status", None, None).await;
    assert_eq!(code, StatusCode::OK, "bob reads before: {status}");

    let seen = b.ehr_access_listened().notifications();
    let person = uuid::Uuid::now_v7().to_string();
    sqlx::query(
        "UPDATE clinical.ehr SET subject_id = $1, subject_namespace = 'demographic' WHERE id = $2",
    )
    .bind(&person)
    .bind(ehr_id)
    .execute(&pool)
    .await
    .expect("the subject moves");
    let (code, _, body) = bob_sends(&reader, "GET", "/ehr_status", None, None).await;
    assert!(
        !code.is_success(),
        "the other replica admits no read on the old subject: {code} {body}"
    );
    assert_eq!(
        b.ehr_access_listened().notifications(),
        seen,
        "the other replica was never notified"
    );
    let (code, _, body) = bob_sends(&reader, "GET", "/ehr_status", None, None).await;
    assert_eq!(
        code,
        StatusCode::OK,
        "the next request is judged on the subject in force: {body}"
    );
}

/// A replica whose listener cannot stay connected reads the settings on
/// every request, so a revocation it was never notified of decides its next
/// request.
#[tokio::test]
async fn a_lost_listener_reads_the_settings_on_every_request() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, writer) = replica(&pool, true).await;
    let (b, reader) = replica(&pool, true).await;
    let ehr = restricted_to_bob(&a, &writer, &pool).await;
    let cutter = tokio::spawn(cut_listeners(pool.clone()));
    wait_until(
        || !b.ehr_access_listened().is_listening(),
        "the replica notices its lost listener",
    )
    .await;
    assert_eq!(
        bob_reads(&reader).await,
        StatusCode::OK,
        "the gate-keeper reads the EHR while the listener is down"
    );
    let carol = common::basic_person(&pool, "carol").await;
    commit(
        &writer,
        &ehr,
        &common::access_settings("restricted", &[carol]),
        2,
    )
    .await;
    assert_eq!(
        bob_reads(&reader).await,
        StatusCode::FORBIDDEN,
        "the revocation decides the replica's next request"
    );
    cutter.abort();
}

/// Terminates every listener session, again and
/// again, so no replica's listener stays connected while the task runs.
async fn cut_listeners(pool: PgPool) {
    loop {
        // NOTE: PostgreSQL 19 pg_terminate_backend, a listener that reconnects is cut again.
        let cut = sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = current_database() AND application_name = $1",
        )
        .bind(ferroehr::policy_register::listen::SESSION_NAME)
        .execute(&pool)
        .await;
        assert!(cut.is_ok(), "the listener sessions are cut: {cut:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A settings store that cannot answer refuses the request `503`, and the
/// service reports it as the server's overload.
#[tokio::test]
async fn a_settings_store_that_cannot_answer_is_503() {
    let (_db, pool) = common::migrated_pool().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    pools.close().await;
    let svc = Arc::new(FerroEhrService::new(&pools));
    let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
    assert!(
        matches!(
            svc.current_ehr_access_settings(ehr_id).await,
            Err(ServiceError::Overloaded(_))
        ),
        "the settings read reports the overload"
    );
    let mut config = AppConfig {
        server: common::server(),
        ..Default::default()
    };
    config.auth.shared.enabled = false;
    let app = common::build_full(config, svc, None, Observability::default()).await;
    let code = common::send_status(
        &app,
        Request::builder()
            .uri(common::full(&format!("/ehr/{EHR_ID}")))
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
}

/// Whether the test database has a backend waiting on a lock of `locktype`.
pub(crate) async fn waiting_on(pool: &PgPool, locktype: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
         WHERE NOT l.granted AND l.locktype = $1 AND a.datname = current_database())",
    )
    .bind(locktype)
    .fetch_one(pool)
    .await
    .expect("pg_locks reads")
}

/// Two replicas committing settings of one class no EHR made before, at
/// once, both reference the one class row: the second insert waits for the
/// first and takes its row once it commits (#6222).
#[tokio::test]
async fn two_replicas_storing_one_new_class_at_once_share_its_row() {
    let (_db, pool) = common::migrated_pool().await;
    let (first, _) = replica(&pool, false).await;
    let (second, _) = replica(&pool, false).await;
    let mut ehrs = Vec::new();
    for svc in [&first, &second] {
        let ehr_id: EhrId = uuid::Uuid::now_v7().to_string().parse().expect("an EHR id");
        Box::pin(svc.create_ehr_with_id_meta(ehr_id, WriteRequest::new(None)))
            .await
            .expect("create the EHR");
        ehrs.push(ehr_id);
    }
    let settings = settings_with("open", vec![consent()]);
    // Each commit stores the class and then stops at its settings row, so the
    // second reaches the class while the first holds it uncommitted.
    let mut held = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let mut gate = sqlx::Connection::begin(&mut *held)
        .await
        .expect("a transaction");
    sqlx::query("LOCK TABLE access_settings IN SHARE MODE")
        .execute(&mut *gate)
        .await
        .expect("hold the settings rows");
    let commits: Vec<_> = [&first, &second]
        .into_iter()
        .zip(ehrs.iter().copied())
        .map(|(svc, ehr_id)| {
            let svc = Arc::clone(svc);
            let settings = settings.clone();
            tokio::spawn(
                async move { common::commit_access_settings(&svc, ehr_id, settings).await },
            )
        })
        .collect();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !(waiting_on(&pool, "transactionid").await && waiting_on(&pool, "relation").await) {
        assert!(
            std::time::Instant::now() < deadline,
            "one commit waits on the other's class, the other on the settings rows"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    gate.commit().await.expect("release the settings rows");
    for commit in commits {
        commit.await.expect("the commit settles");
    }
    let classes: Vec<i64> = sqlx::query_scalar(
        "SELECT class_id FROM access_settings WHERE ehr_id = ANY($1) ORDER BY ehr_id",
    )
    .bind(
        ehrs.iter()
            .map(|e| uuid::Uuid::from(*e))
            .collect::<Vec<_>>(),
    )
    .fetch_all(&pool)
    .await
    .expect("the settings rows read");
    let stored: Vec<i64> = sqlx::query_scalar("SELECT id FROM access_class")
        .fetch_all(&pool)
        .await
        .expect("the classes read");
    assert_eq!(stored.len(), 1, "one class row: {stored:?}");
    assert_eq!(
        classes,
        vec![stored[0], stored[0]],
        "both EHRs reference it"
    );
}

/// Commits the EHR's `EHR_STATUS` with `change` applied, as the administrator
/// through `app`, over the version it reads first.
async fn change_status(app: &Router, change: impl FnOnce(&mut Value)) {
    let path = format!("/ehr/{EHR_ID}/ehr_status");
    let (code, headers, body) = common::send(
        app,
        request(&path, "root")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "the EHR_STATUS: {body}");
    let tag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("an ETag")
        .to_owned();
    let mut status: Value = serde_json::from_str(&body).expect("the EHR_STATUS");
    status
        .as_object_mut()
        .expect("an object")
        .shift_remove("uid");
    change(&mut status);
    let (code, _, body) = common::send(
        app,
        request(&path, "root")
            .method("PUT")
            .header("if-match", tag)
            .header("prefer", "return=minimal")
            .body(Body::from(status.to_string()))
            .expect("a request"),
    )
    .await;
    assert!(code.is_success(), "the EHR_STATUS commit: {code} {body}");
}

/// A change of the status the access copy is not revised by, by name.
type Unrelated = (&'static str, fn(&mut Value));

/// Sets the status subject to `id` under `namespace`.
fn subject(namespace: &'static str, id: String) -> impl FnOnce(&mut Value) {
    move |status| {
        status["subject"] = json!({ "_type": "PARTY_SELF",
            "external_ref": { "_type": "PARTY_REF", "namespace": namespace, "type": "PERSON",
                "id": { "_type": "GENERIC_ID", "value": id, "scheme": "local" } } });
    }
}

/// Asserts that `svc` received no notification after `seen` but the control
/// one this sends for another EHR: notifications reach a listener in commit
/// order, so any earlier one would have been counted first.
async fn notified_only_by_control(pool: &PgPool, svc: &FerroEhrService, seen: u64) {
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(ferroehr::storage::access_projection::CHANNEL)
        .bind(uuid::Uuid::now_v7().to_string())
        .execute(pool)
        .await
        .expect("the control notification");
    wait_until(
        || svc.ehr_access_listened().notifications() > seen,
        "the control notification arrives",
    )
    .await;
    assert_eq!(
        svc.ehr_access_listened().notifications(),
        seen + 1,
        "the status commit notified no replica"
    );
}

/// An `EHR_STATUS` commit drops the committing replica's copy of the EHR's
/// access facts exactly when it moves the subject, its id or its namespace,
/// the only part of the status the copy is revised by (#6238): a changed
/// name, `other_details` or `is_queryable` keeps the copy and notifies no
/// replica, and a moved subject is in the copy the next decision reads.
#[tokio::test]
async fn a_status_commit_drops_the_access_copy_only_when_it_moves_the_subject() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, app) = replica(&pool, true).await;
    restricted_to_bob(&a, &app, &pool).await;
    let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
    assert_eq!(bob_reads(&app).await, StatusCode::OK, "bob reads before");
    let kept = a.ehr_access_entry(ehr_id).await.expect("the copy");
    let unrelated: [Unrelated; 3] = [
        ("name", |s: &mut Value| {
            s["name"]["value"] = json!("renamed");
        }),
        ("other_details", |s: &mut Value| {
            s["other_details"] = json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0001",
                    "name": { "_type": "DV_TEXT", "value": "details" }, "items": [] });
        }),
        ("is_queryable", |s: &mut Value| {
            s["is_queryable"] = json!(false);
        }),
    ];
    for (what, change) in unrelated {
        let seen = a.ehr_access_listened().notifications();
        change_status(&app, change).await;
        notified_only_by_control(&pool, &a, seen).await;
        let entry = a.ehr_access_entry(ehr_id).await.expect("the copy");
        assert!(
            Arc::ptr_eq(&entry.settings, &kept.settings) && entry.revision == kept.revision,
            "a changed {what} keeps the copy"
        );
        assert_eq!(bob_reads(&app).await, StatusCode::OK, "after {what}");
    }
    let person = uuid::Uuid::now_v7().to_string();
    let moves = [
        (
            "a new subject",
            "demographic",
            uuid::Uuid::now_v7().to_string(),
        ),
        ("a new id", "demographic", person.clone()),
        ("a new namespace", "hospital", person),
    ];
    for (what, namespace, id) in moves {
        change_status(&app, subject(namespace, id.clone())).await;
        let entry = a.ehr_access_entry(ehr_id).await.expect("the copy");
        assert_eq!(
            entry.subject,
            Some(ferroehr::storage::access_projection::EhrSubject::new(
                namespace, &id
            )),
            "{what} is in the copy right after the commit"
        );
        assert_eq!(
            bob_reads(&app).await,
            StatusCode::OK,
            "the next decision after {what} is judged on the subject in force"
        );
    }
}

/// A status commit that moves only the subject's namespace notifies the
/// other replica (#6238), whose next decision is judged on the new subject
/// on its first attempt.
#[tokio::test]
async fn a_moved_subject_namespace_notifies_another_replica() {
    let (_db, pool) = common::migrated_pool().await;
    let (a, writer) = replica(&pool, true).await;
    let (b, reader) = replica(&pool, true).await;
    restricted_to_bob(&a, &writer, &pool).await;
    let ehr_id: EhrId = EHR_ID.parse().expect("an EHR id");
    let person = uuid::Uuid::now_v7().to_string();
    let seen = b.ehr_access_listened().notifications();
    change_status(&writer, subject("demographic", person.clone())).await;
    assert!(
        b.ehr_access_listened()
            .notified_after(seen, Duration::from_secs(10))
            .await,
        "the subject reaches the other replica"
    );
    assert_eq!(bob_reads(&reader).await, StatusCode::OK, "bob reads before");
    let seen = b.ehr_access_listened().notifications();
    change_status(&writer, subject("hospital", person.clone())).await;
    assert!(
        b.ehr_access_listened()
            .notified_after(seen, Duration::from_secs(10))
            .await,
        "a moved namespace notifies the other replica"
    );
    assert_eq!(
        bob_reads(&reader).await,
        StatusCode::OK,
        "the other replica's next decision is judged on the new subject at once"
    );
    assert_eq!(
        b.ehr_access_entry(ehr_id).await.expect("the copy").subject,
        Some(ferroehr::storage::access_projection::EhrSubject::new(
            "hospital", &person
        )),
        "the other replica's copy holds the new namespace"
    );
}
