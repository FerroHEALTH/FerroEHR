// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION create judged on the copies alone, with no gate read
//! (#7658): its guarded statement requires the store to hold what the copies
//! held, and a store that moved between the judgement and the statement
//! makes the request run again on the path that reads the store first, so it
//! answers byte for byte as a request sent after the move. An EHR deleted, a
//! restriction of processing (GDPR Art. 18), an EHR made unmodifiable (RM ehr
//! master04 §EHR Active Status) and an EHDS Art. 8 restriction each land in
//! that window here. No openEHR spec governs how a commit is run: our own
//! design.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::Router;
use http::StatusCode;
use serde_json::Value;
use sqlx::PgPool;

use crate::access_evaluator_http::{Step, app_seamed, ehr_with_composition, naming, send};
use crate::common::{self, BASE};

/// The caller of every create: a professional the access evaluator judges,
/// so the create is judged on the copies alone.
const NURSE: &str = "nurse";

/// What the seam runs once, on a task of its own, as another replica would.
type Pending = Arc<Mutex<Option<Pin<Box<dyn Future<Output = ()> + Send>>>>>;

/// The evaluator's app with a seam that runs what [`Pending`] holds, once,
/// between a write's judgement and its statement.
async fn armed_app() -> (
    testkit::TestDb,
    PgPool,
    Arc<ferroehr::service::FerroEhrService>,
    Router,
    Pending,
) {
    let pending: Pending = Arc::default();
    let held = Arc::clone(&pending);
    let step: Step = Arc::new(move || {
        let held = Arc::clone(&held);
        Box::pin(async move {
            let next = held.lock().expect("the pending step").take();
            if let Some(next) = next {
                tokio::spawn(next).await.expect("the step runs");
            }
        })
    });
    let (db, pool) = common::migrated_pool().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let (db, pool, svc, app) = Box::pin(app_seamed(
        crate::party_binding_http::mapping(),
        (db, pool),
        &pools,
        Some(step),
    ))
    .await;
    (db, pool, svc, app, pending)
}

/// Arms `pending` with `step`.
fn arm(pending: &Pending, step: impl Future<Output = ()> + Send + 'static) {
    *pending.lock().expect("the pending step") = Some(Box::pin(step));
}

/// `user`'s commit of the IPS composition to `ehr`.
async fn commit(app: &Router, ehr: &str, user: &str) -> (StatusCode, String) {
    send(
        app,
        "POST",
        &format!("{BASE}/ehr/{ehr}/composition"),
        user,
        None,
        Some((
            "application/json",
            common::ips_canonical_composition().to_string(),
        )),
    )
    .await
}

/// `body` less what differs between any two answers: the problem's
/// `instance` and the EHR id `ehr` it names.
fn unique(body: &str, ehr: &str) -> String {
    let mut problem: Value = serde_json::from_str(body).expect("a problem body");
    problem
        .as_object_mut()
        .map(|problem| problem.remove("instance"));
    problem.to_string().replace(ehr, "{ehr_id}")
}

/// The number of versions `ehr` holds.
async fn versions(pool: &PgPool, ehr: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM version WHERE ehr_id = $1::uuid")
        .bind(ehr)
        .fetch_one(pool)
        .await
        .expect("a count")
}

/// A write that moves nothing the create was judged on leaves it standing:
/// the create commits once, with the other write beside it.
#[tokio::test]
async fn a_write_beside_it_leaves_the_create_standing() {
    let (_db, pool, _svc, app, pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let before = versions(&pool, &ehr).await;
    let beside = app.clone();
    let target = ehr.clone();
    arm(&pending, async move {
        let (status, body) = commit(&beside, &target, NURSE).await;
        assert_eq!(status, StatusCode::CREATED, "the write beside: {body}");
    });
    let (status, body) = commit(&app, &ehr, NURSE).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        versions(&pool, &ehr).await,
        before + 2,
        "both creates landed"
    );
}

/// An EHR deleted under the create answers it as an EHR that never existed.
#[tokio::test]
async fn an_ehr_deleted_under_a_create_answers_as_an_unknown_one() {
    let (_db, pool, svc, app, pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let id: ferroehr::ids::EhrId = ehr.parse().expect("an EHR id");
    arm(&pending, async move {
        svc.admin_ehr_delete(id).await.expect("the EHR is deleted");
    });
    let (raced, raced_body) = commit(&app, &ehr, NURSE).await;
    let unknown = "0f0e0d0c-0b0a-4908-8706-050403020100";
    let (after, after_body) = commit(&app, unknown, NURSE).await;
    assert_eq!(raced, StatusCode::NOT_FOUND, "{raced_body}");
    assert_eq!(raced, after, "{after_body}");
    assert_eq!(unique(&raced_body, &ehr), unique(&after_body, unknown));
    assert_eq!(versions(&pool, &ehr).await, 0, "nothing was written");
}

/// A restriction of processing set under the create refuses it as one set
/// before it was sent, writing nothing (GDPR Art. 18(2)).
#[tokio::test]
async fn a_restriction_of_processing_set_under_a_create_refuses_it() {
    let (_db, pool, _svc, app, pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let before = versions(&pool, &ehr).await;
    let (marking, target) = (pool.clone(), ehr.clone());
    arm(&pending, async move {
        sqlx::query("UPDATE ehr SET restricted_at = now() WHERE id = $1::uuid")
            .bind(target)
            .execute(&marking)
            .await
            .expect("the restriction is set");
    });
    let (raced, raced_body) = commit(&app, &ehr, NURSE).await;
    let (after, after_body) = commit(&app, &ehr, NURSE).await;
    assert_eq!(raced, StatusCode::FORBIDDEN, "{raced_body}");
    assert_eq!(raced, after, "{after_body}");
    assert_eq!(unique(&raced_body, &ehr), unique(&after_body, &ehr));
    assert_eq!(versions(&pool, &ehr).await, before, "nothing was written");
}

/// An EHR made unmodifiable under the create refuses it with the `409` a
/// create sent after answers (RM ehr master04 §EHR Active Status).
#[tokio::test]
async fn an_ehr_made_unmodifiable_under_a_create_refuses_it() {
    let (_db, pool, _svc, app, pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let before = versions(&pool, &ehr).await;
    let (flipping, target) = (pool.clone(), ehr.clone());
    arm(&pending, async move {
        sqlx::query("UPDATE ehr SET is_modifiable = false WHERE id = $1::uuid")
            .bind(target)
            .execute(&flipping)
            .await
            .expect("the EHR is made unmodifiable");
    });
    let (raced, raced_body) = commit(&app, &ehr, NURSE).await;
    let (after, after_body) = commit(&app, &ehr, NURSE).await;
    assert_eq!(raced, StatusCode::CONFLICT, "{raced_body}");
    assert_eq!(raced, after, "{after_body}");
    assert_eq!(unique(&raced_body, &ehr), unique(&after_body, &ehr));
    assert_eq!(versions(&pool, &ehr).await, before, "nothing was written");
}

/// An EHDS Art. 8 restriction of the nurse committed under her create
/// answers it with the `404` of an EHR that does not exist, byte for byte,
/// so the restriction stays invisible, and writes nothing.
#[tokio::test]
async fn a_restriction_added_under_a_create_answers_as_an_unknown_ehr() {
    let (_db, pool, svc, app, pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    let nurse = common::basic_person(&pool, NURSE).await;
    let (status, body) = commit(&app, &ehr, NURSE).await;
    assert_eq!(status, StatusCode::CREATED, "the nurse writes: {body}");
    let before = versions(&pool, &ehr).await;
    let mut restriction = common::access_directive("restriction", &[]);
    restriction["applies_to"] = naming(nurse);
    let id: ferroehr::ids::EhrId = ehr.parse().expect("an EHR id");
    arm(&pending, async move {
        common::commit_access_settings(&svc, id, common::directive_settings(&[restriction])).await;
    });
    let (raced, raced_body) = commit(&app, &ehr, NURSE).await;
    let unknown = "0f0e0d0c-0b0a-4908-8706-050403020100";
    let (absent, absent_body) = commit(&app, unknown, NURSE).await;
    assert_eq!(raced, StatusCode::NOT_FOUND, "{raced_body}");
    assert_eq!(raced, absent, "{absent_body}");
    assert_eq!(unique(&raced_body, &ehr), unique(&absent_body, unknown));
    assert!(!raced_body.contains("refused-"), "{raced_body}");
    assert_eq!(
        versions(&pool, &ehr).await,
        before + 1,
        "only the settings' version was written"
    );
}

/// A create judged on the copies reads back as the version it wrote: its
/// `VERSION` envelope and its `Last-Modified` instant are the ones the store
/// keeps, at the microsecond precision of `timestamptz`.
#[tokio::test]
async fn a_create_reads_back_as_the_version_it_wrote() {
    let (_db, pool, _svc, app, _pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let (status, body) = commit(&app, &ehr, NURSE).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uid = serde_json::from_str::<Value>(&body).expect("the composition")["uid"]["value"]
        .as_str()
        .expect("the version uid")
        .to_owned();
    let vo = uid.split("::").next().expect("the object id").to_owned();
    let read = format!(
        "{BASE}/ehr/{ehr}/versioned_composition/{vo}/version/{}",
        uid.replace("::", "%3A%3A")
    );
    let (status, body) = send(&app, "GET", &read, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let version: Value = serde_json::from_str(&body).expect("the VERSION");
    assert_eq!(version["uid"]["value"], uid.as_str(), "{body}");
}

/// A create judged on the copies that writes its item tags after its
/// statement stands on the snapshot the statement proved the copies at, so
/// the tags' own write checks its fences against it and lands.
#[tokio::test]
async fn a_create_with_item_tags_writes_them_after_its_statement() {
    let (_db, pool, _svc, app, _pending) = Box::pin(armed_app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    common::basic_person(&pool, NURSE).await;
    let (status, _, body) = common::send(
        &app,
        http::Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(
                http::header::AUTHORIZATION,
                crate::access_evaluator_http::credential(NURSE),
            )
            .header(http::header::CONTENT_TYPE, "application/json")
            .header("Prefer", "return=representation")
            .header("openehr-item-tag", "key=\"category\",value=\"final\"")
            .body(axum::body::Body::from(
                common::ips_canonical_composition().to_string(),
            ))
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}
