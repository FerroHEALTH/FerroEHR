// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The person's own access trail while a composition is held from them
//! (#4351): EHDS Art. 9 with Art. 3(3).
//!
//! Regulation (EU) 2025/327 Art. 9(1) gives the person the record of every
//! access to their data, and Art. 3(3) delays their access to newly
//! registered data "until a health professional is able to properly
//! communicate and explain" it (`docs/law/eu/ehds/text.html`). The tests
//! assert that the subject-scoped ITI-81 read, the person's own trail, leaves
//! out the records about a held composition until it is released or its
//! limit passes, and then serves them with their original time, while the
//! controller's read shows them throughout. No openEHR spec governs it: our
//! own design/extension.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::party_binding::grants::operation::{GrantCeiling, Operation};
use ferroehr::policy_register::Register;
use ferroehr::system_log::sender::{
    AuditHandle, ResolvedSubject, SubjectLookup, SubjectResolver, start,
};
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::Value;
use sqlx::PgPool;

use crate::common;
use crate::common::{BASE, EXT};
use crate::person_log_while_held_http::two_compositions;

/// The patient every EHR of the deployment resolves to.
const PATIENT: &str = "patient-7";

/// A deployment that holds patient summaries for 72 hours, audits to the
/// local store with every EHR resolving to [`PATIENT`], and gates by role:
/// `dr` a professional, `reader` one who may not write, `root` the controller, `portal` the person's portal
/// holding a `read_subject_audit` grant in the CDR.
async fn app() -> (testkit::TestDb, PgPool, Router) {
    let (db, pool) = common::migrated_pool().await;
    let audit = common::local_audit();
    let resolver: SubjectResolver = Arc::new(|_ehr_id| {
        Box::pin(async {
            SubjectLookup::Found(ResolvedSubject {
                id: PATIENT.to_owned(),
                namespace: Some(common::TEST_SUBJECTS.to_owned()),
            })
        })
    });
    let (sender, _handle): (_, AuditHandle) = start(audit, Some(resolver), pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        common::binding_service(&pool)
            .with_audit(sender)
            .with_audit_store(AuditStore::new(pool.clone()))
            .with_binding_mapping(crate::party_binding_http::mapping())
            .with_grant_ceiling(GrantCeiling::new([Operation::ReadSubjectAudit])),
    );
    svc.put_policy_register(
        Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
    )
    .await
    .expect("turn the access delay on");
    svc.mirror_category_map()
        .await
        .expect("mirror the category map");
    let mut config = common::api_config(true);
    common::with_basic_users(
        &mut config,
        &svc,
        &pool,
        &[
            ("dr", &["USER"]),
            ("root", &["ADMIN"]),
            ("portal", &["PORTAL"]),
            ("reader", &["READONLY"]),
        ],
    )
    .await;
    common::grant_to(&svc, &pool, "portal", Operation::ReadSubjectAudit).await;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let handle = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let app = common::build_full(config, svc, handle, Observability::default()).await;
    let (status, body) = send(
        &app,
        "POST",
        &format!("{BASE}/definition/template/adl1.4"),
        Some(("application/xml", common::ips_opt_xml())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (db, pool, app)
}

/// Sends `method uri` as the professional `dr` with an optional body.
async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<(&str, String)>,
) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, common::basic_credential("dr"))
        .header(header::ACCEPT, "application/json")
        .header("Prefer", "return=representation");
    let req = match body {
        Some((content_type, body)) => req
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body)),
        None => req.body(Body::empty()),
    }
    .unwrap();
    common::send_body(app, req).await
}

/// Creates an EHR of [`PATIENT`] as `dr`; returns its id.
async fn ehr(app: &Router) -> String {
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/ehr"),
        Some(("application/json", common::subject_status(PATIENT))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    serde_json::from_str::<Value>(&body).expect("EHR json")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned()
}

/// Commits the IPS composition into `ehr` as `dr`, which the deployment holds
/// from the person; returns its object id once the access record of the
/// commit is in the trail.
async fn commit(app: &Router, pool: &PgPool, ehr: &str) -> String {
    let (status, headers, body) = common::send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::AUTHORIZATION, common::basic_credential("dr"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(common::ips_canonical_composition().to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {body}");
    let vo = common::etag_uid(&headers)
        .split("::")
        .next()
        .expect("object id")
        .to_owned();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.access_trail WHERE resource_id LIKE $1 || '::%'",
        )
        .bind(&vo)
        .fetch_one(pool)
        .await
        .expect("read the trail");
        if stored > 0 {
            return vo;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no access record of the commit of {vo}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The records of the trail of [`PATIENT`] as `user` reads it.
async fn trail(app: &Router, user: &str) -> Vec<Value> {
    let req = Request::get(common::full(&format!(
        "/fhir/r4/AuditEvent?date=ge2020-01-01&patient={PATIENT}&_count=1000"
    )))
    .header(header::AUTHORIZATION, common::basic_credential(user))
    .body(Body::empty())
    .unwrap();
    let (status, body) = common::send_body(app, req).await;
    assert_eq!(status, StatusCode::OK, "ITI-81 read: {body}");
    let bundle: Value = serde_json::from_str(&body).expect("searchset");
    bundle["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["resource"].clone())
        .collect()
}

/// The `recorded` instants of the records naming `vo` in the trail of
/// [`PATIENT`] as `user` reads it.
async fn recorded(app: &Router, user: &str, vo: &str) -> Vec<String> {
    trail(app, user)
        .await
        .iter()
        .filter(|record| record.to_string().contains(vo))
        .map(|record| record["recorded"].as_str().expect("recorded").to_owned())
        .collect()
}

/// A record about a held composition is absent from the person's trail until
/// a professional releases it, and then present with its original time; the
/// controller reads it throughout.
#[tokio::test]
async fn a_record_about_a_held_composition_appears_in_the_persons_trail_at_release() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;

    let controller = recorded(&app, "root", &vo).await;
    assert!(!controller.is_empty(), "the controller reads the record");
    assert_eq!(
        recorded(&app, "portal", &vo).await,
        Vec::<String>::new(),
        "the person does not see a record about the held composition"
    );

    let (status, body) = send(
        &app,
        "POST",
        &format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");

    let person = recorded(&app, "portal", &vo).await;
    for at in &controller {
        assert!(
            person.contains(at),
            "{at} with its original time: {person:?}"
        );
    }
}

/// A hold that passes its limit unreleased shows the person the records it
/// held back, each with its original time.
#[tokio::test]
async fn a_record_about_a_held_composition_appears_in_the_persons_trail_at_expiry() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;
    let controller = recorded(&app, "root", &vo).await;
    assert!(!controller.is_empty(), "the controller reads the record");
    assert_eq!(
        recorded(&app, "portal", &vo).await,
        Vec::<String>::new(),
        "the person does not see a record about the held composition"
    );

    // The limit passing, without waiting 72 hours for it.
    sqlx::query(
        "UPDATE clinical.access_delay SET withheld_at = now() - interval '73 hours', \
         withheld_until = now() - interval '1 hour' WHERE vo_id = $1::uuid",
    )
    .bind(&vo)
    .execute(&pool)
    .await
    .expect("age the hold");

    let person = recorded(&app, "portal", &vo).await;
    for at in &controller {
        assert!(
            person.contains(at),
            "{at} with its original time: {person:?}"
        );
    }
}

/// Sends the administrator's `body` to the admin route `path`, and waits until
/// the record of the act on `resource` is in the trail.
async fn act(app: &Router, pool: &PgPool, path: &str, body: &Value, resource: &str) {
    let req = Request::post(format!("{EXT}/admin/{path}"))
        .header(header::AUTHORIZATION, common::basic_credential("root"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, answer) = common::send_body(app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{path}: {answer}");
    stored(pool, resource).await;
}

/// Waits until a record of an access to `resource` is in the trail.
async fn stored(pool: &PgPool, resource: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let stored: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM audit.access_trail WHERE resource_id = $1)",
        )
        .bind(resource)
        .fetch_one(pool)
        .await
        .expect("read the trail");
        if stored {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no access record of {resource}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A restriction and a retention hold of a composition held from the person
/// are in the controller's trail and not in the person's, which would tell
/// them that a result exists (EHDS Art. 3(3)); its release shows them.
#[tokio::test]
async fn an_act_on_a_held_composition_is_not_told_to_the_person() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;
    let acts = [
        (
            "restriction",
            serde_json::json!({ "ehr_id": ehr, "vo_id": vo, "ground": "gdpr-18-1-a" }),
            format!("restriction:{vo}"),
        ),
        (
            "restriction/lift",
            serde_json::json!({ "ehr_id": ehr, "vo_id": vo }),
            format!("restriction:{vo}"),
        ),
        (
            "retention/hold",
            serde_json::json!({ "vo_id": vo, "held": true }),
            format!("retention-hold:{vo}"),
        ),
    ];
    for (path, body, resource) in acts {
        act(&app, &pool, path, &body, &resource).await;
    }
    for register in ["restriction", "retention-hold"] {
        let named = format!("{register}:{vo}");
        assert!(
            !recorded(&app, "root", &named).await.is_empty(),
            "the controller reads the record of {register}"
        );
    }
    assert_eq!(
        recorded(&app, "portal", &vo).await,
        Vec::<String>::new(),
        "the person is told of no act on it"
    );

    let (status, body) = send(
        &app,
        "POST",
        &format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    assert!(
        !recorded(&app, "portal", &format!("restriction:{vo}"))
            .await
            .is_empty(),
        "the release shows the record"
    );
}

/// The record of a CONTRIBUTION is in the person's trail once a document in it is
/// theirs to read (EHDS Art. 3(3)).
#[tokio::test]
async fn the_record_of_a_contribution_waits_for_the_documents_in_it() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;
    let contribution: String = sqlx::query_scalar(
        "SELECT contribution_id::text FROM clinical.version WHERE vo_id = $1::uuid",
    )
    .bind(&vo)
    .fetch_one(&pool)
    .await
    .expect("the CONTRIBUTION of the commit");
    let uri = format!("{BASE}/ehr/{ehr}/contribution/{contribution}");
    let (status, body) = send(&app, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stored(&pool, &contribution).await;

    let controller = recorded(&app, "root", &contribution).await;
    assert!(!controller.is_empty(), "the controller reads the record");
    let person = recorded(&app, "portal", &contribution).await;
    assert_eq!(person, Vec::<String>::new(), "before the release");

    let release = format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release");
    let (status, body) = send(&app, "POST", &release, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    let person = recorded(&app, "portal", &contribution).await;
    assert_eq!(person, controller, "after it, with the original times");
}

/// The record of a CONTRIBUTION with one held document and one the person reads is in
/// their trail in the same words while the hold lasts and after it, without the
/// categories of the two.
#[tokio::test]
async fn the_record_of_a_contribution_with_an_open_document_never_changes() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    let set = two_compositions(&common::api_config(true).api.system_id(), "dr");
    let json = Some(("application/json", set.to_string()));
    let (status, body) = send(&app, "POST", &uri, json).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (id, members): (String, Vec<String>) = sqlx::query_as(
        "SELECT contribution_id::text, array_agg(vo_id::text) FROM clinical.version \
         GROUP BY contribution_id HAVING count(*) = 2",
    )
    .fetch_one(&pool)
    .await
    .expect("the CONTRIBUTION of the commit");
    stored(&pool, &id).await;
    assert_eq!(about(&app, "portal", &id).await, Vec::<String>::new());

    let mut shown = Vec::new();
    for vo in &members {
        let release = format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release");
        let (status, body) = send(&app, "POST", &release, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
        shown.push(about(&app, "portal", &id).await);
    }
    assert_eq!(shown[0].len(), 1, "with one held: {shown:?}");
    assert_eq!(shown[0], shown[1], "with none held");
    assert!(!shown[0][0].contains("\"ehds-category\""), "{shown:?}");
}

/// A refused release, a change of the tags and a read of the register of holds are in
/// the controller's trail, which names the composition, and not in the person's while
/// it is held; released and held again, nothing of the first hold is.
#[tokio::test]
async fn no_act_during_a_hold_is_told_to_the_person() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;
    let release = format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release");
    let request = Request::post(&release)
        .header(header::AUTHORIZATION, common::basic_credential("reader"))
        .body(Body::empty())
        .unwrap();
    let (status, body) = common::send_body(&app, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let tags = serde_json::json!([{ "key": "follow-up", "value": "ward 3" }]).to_string();
    let uri = format!("{BASE}/ehr/{ehr}/composition/{vo}/tags");
    let (status, body) = send(&app, "PUT", &uri, Some(("application/json", tags))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let request = Request::get(format!("{EXT}/admin/access-delay?ehr_id={ehr}"))
        .header(header::AUTHORIZATION, common::basic_credential("root"))
        .body(Body::empty())
        .unwrap();
    let (status, body) = common::send_body(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stored(&pool, "access-delay:ehr-wide").await;

    let release_op = "composition_access_delay_update";
    let told = [release_op, "composition_tags_update", "access-delay"];
    for act in told {
        told_to_the_controller(&app, act).await;
        assert_eq!(about(&app, "portal", act).await, Vec::<String>::new());
    }
    for act in [release_op, "composition_tags_update"] {
        for record in about(&app, "root", act).await {
            assert!(record.contains(&vo), "{act} names it: {record}");
        }
    }

    let (status, body) = send(&app, "POST", &release, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    let register = "access-delay:ehr-wide";
    assert_eq!(about(&app, "portal", register).await, Vec::<String>::new());
    let named = format!("access-delay:{vo}");
    assert!(!about(&app, "portal", &named).await.is_empty(), "released");
    let hold = serde_json::json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss" });
    act(&app, &pool, "access-delay", &hold, &named).await;
    for act in told {
        assert_eq!(
            about(&app, "portal", act).await,
            Vec::<String>::new(),
            "{act}"
        );
    }
    assert_eq!(about(&app, "portal", &vo).await, Vec::<String>::new());
}

/// Waits until a record that says `text` is in the controller's trail.
async fn told_to_the_controller(app: &Router, text: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while about(app, "root", text).await.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the controller reads {text}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The records that say `text` in the trail as `user` reads it, each as text.
async fn about(app: &Router, user: &str, text: &str) -> Vec<String> {
    trail(app, user)
        .await
        .iter()
        .map(Value::to_string)
        .filter(|record| record.contains(text))
        .collect()
}

/// Where the delay may hold, the person's trail shows a query without its count
/// and its categories, before a release and after it alike.
#[tokio::test]
async fn the_record_of_a_query_shows_the_person_no_summary_of_its_answer() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &pool, &ehr).await;
    let aql = urlencoding::encode("SELECT c FROM EHR e CONTAINS COMPOSITION c");
    let uri = format!("{BASE}/query/aql?ehr_id={ehr}&q={aql}");
    let (status, body) = send(&app, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let controller = loop {
        let found = queries(&app, "root").await;
        if !found.is_empty() {
            break found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no record of the query"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let summary = [
        "\"delivered\"",
        "\"ehds-category\"",
        "\"ehds-retention-period\"",
    ];
    for told in summary {
        assert!(controller[0].contains(told), "{told}: {}", controller[0]);
    }
    let release = format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release");
    let held = queries(&app, "portal").await;
    let (status, body) = send(&app, "POST", &release, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    let released = queries(&app, "portal").await;
    assert_eq!(held, released, "the release changes nothing of it");
    assert_eq!(held.len(), controller.len(), "the query itself is shown");
    for told in summary {
        assert!(!held[0].contains(told), "{told}: {}", held[0]);
    }
    let commit = trail(&app, "portal").await;
    let commit = commit
        .iter()
        .map(Value::to_string)
        .find(|record| record.contains(&vo));
    let commit = commit.expect("the record of the document");
    assert!(
        commit.contains("\"ehds-category\""),
        "its own categories: {commit}"
    );
}

/// The records of queries of a clinician in the trail as `user` reads it, each as
/// text.
async fn queries(app: &Router, user: &str) -> Vec<String> {
    about(app, user, "\"query_execute_adhoc_query").await
}
