// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The repair of an EHR held closed by `EHR_ACCESS` settings that do not
//! parse, end to end over the assembled router (#4853).
//!
//! The tests assert that an operator's repair commits a new
//! `EHR_ACCESS` version with its own commit audit and contribution, that the
//! EHR is then served under the new settings, that the repair is an access
//! record naming the operator, and that it is refused for an EHR that is not
//! held, and for settings that do not parse. No openEHR specification governs
//! FerroEHR's access-control scheme: our own design.

use ferroehr::service::ehr::access_projection::Rebuild;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::operator::Act;
use ferroehr::service::response::ResourceMeta;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;

/// The EHR whose settings are stored unreadable.
const HELD: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
/// An EHR with the default, settings-less `EHR_ACCESS`.
const OPEN: &str = "7c1b9d3e-2a45-4f6b-9c8d-0e1f2a3b4c5d";
fn basic(name: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{name}:pw").as_bytes())
    )
}

/// Settings that restrict the EHR to the Basic user `user` as its gate-keeper.
async fn restricted_to(pool: &PgPool, user: &str) -> Value {
    common::access_settings("restricted", &[common::basic_person(pool, user).await])
}

/// An audited app with RBAC on, an administrator and two clinicians, over
/// [`HELD`], whose stored settings no longer parse, and [`OPEN`].
async fn app() -> (testkit::TestDb, PgPool, Router, Arc<FerroEhrService>) {
    let (db, pool) = common::migrated_pool().await;
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = common::binding_service(&pool)
        .with_audit(sender)
        .with_audit_store(AuditStore::new(pool.clone()));
    for id in [HELD, OPEN] {
        Box::pin(
            svc.create_ehr_with_id_meta(id.parse().expect("an EHR id"), WriteRequest::new(None)),
        )
        .await
        .expect("create the EHR");
    }
    let mut config = common::api_config(true);
    common::with_basic_users(
        &mut config,
        &svc,
        &pool,
        &[
            ("root", &["ADMIN"]),
            ("bob", &["USER"]),
            ("carol", &["USER"]),
        ],
    )
    .await;
    let held: ferroehr::ids::EhrId = HELD.parse().expect("an EHR id");
    let ehr =
        openehr_its::json::to_canonical_value(&svc.ehr_read(held).await.expect("the EHR").body);
    svc.create_ehr_contribution(
        held,
        access_contribution(&ehr, &restricted_to(&pool, "bob").await),
    )
    .await
    .expect("the settings commit");
    common::store_default_access(&pool, held, "bogus").await;
    svc.rebuild_ehr_access_projection(Rebuild::Refill)
        .await
        .expect("the projection is rebuilt from the stored bodies");
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let svc = Arc::new(svc);
    let app = common::build_full(config, Arc::clone(&svc), authz, Observability::default()).await;
    (db, pool, app, svc)
}

/// The CONTRIBUTION that commits `settings` as the second `EHR_ACCESS`
/// version of the EHR `ehr` (its `EHR` object) names.
fn access_contribution(ehr: &Value, settings: &Value) -> Value {
    let access_vo = ehr["ehr_access"]["id"]["value"]
        .as_str()
        .expect("EHR.ehr_access.id.value");
    let audit = json!({
        "change_type": {
            "_type": "DV_CODED_TEXT", "value": "modification",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "251"
            }
        },
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "seed" }
    });
    json!({
        "_type": "CONTRIBUTION",
        "versions": [ {
            "_type": "ORIGINAL_VERSION",
            "commit_audit": audit,
            "lifecycle_state": {
                "_type": "DV_CODED_TEXT", "value": "complete",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "532"
                }
            },
            "preceding_version_uid": {
                "value": format!("{access_vo}::{}::1", ferroehr::service::DEFAULT_SYSTEM_ID)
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
        } ],
        "audit": audit
    })
}

/// Reads `path` as `user`.
async fn get(app: &Router, path: &str, user: &str) -> (StatusCode, String) {
    let req = Request::get(common::full(path))
        .header(header::AUTHORIZATION, basic(user))
        .header(header::ACCEPT, "application/json")
        .body(Body::empty())
        .expect("request");
    common::send_body(app, req).await
}

/// The operator repairs `ehr` with `settings`, as `ferroehr ehr-access repair`
/// does.
async fn repair(
    svc: &FerroEhrService,
    ehr: &str,
    settings: &Value,
) -> Result<ResourceMeta, ServiceError> {
    let act = Act {
        operation: "admin_ehr_access_repair",
        action: EventActionCode::Update,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    let ehr = ehr.parse().expect("an EHR id");
    let repair = svc.repair_ehr_access_settings(ehr, settings.clone());
    svc.operate(common::operator("root"), act, repair).await
}

/// The `(action, principal)` of every stored access record on `resource`,
/// polled until `expected` have landed.
async fn trail(pool: &PgPool, resource: &str, expected: usize) -> Vec<(String, String)> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT action, principal FROM audit.access_trail \
             WHERE resource_id = $1 ORDER BY chain_seq",
        )
        .bind(resource)
        .fetch_all(pool)
        .await
        .expect("read the trail");
        if rows.len() >= expected {
            return rows
                .into_iter()
                .map(|(action, principal)| (action, principal.unwrap_or_default()))
                .collect();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {} of {expected} records on {resource} landed",
            rows.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The operator's repair commits the third `EHR_ACCESS` version as a
/// modification under its own contribution, the EHR is served again under the
/// new settings, and the repair is an access record naming the operator.
#[tokio::test]
async fn an_operator_repairs_a_held_ehr() {
    let (_db, pool, app, svc) = Box::pin(app()).await;
    let ehr = format!("/ehr/{HELD}");
    assert_eq!(
        get(&app, &ehr, "bob").await.0,
        StatusCode::INTERNAL_SERVER_ERROR,
        "the EHR is held before the repair"
    );

    let repaired = repair(&svc, HELD, &restricted_to(&pool, "carol").await)
        .await
        .expect("the held EHR is repaired");
    let version_uid = repaired.uid.as_str();
    assert!(version_uid.ends_with("::3"), "{version_uid}");

    let (status, body) = get(&app, &ehr, "carol").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the new settings name carol their gate-keeper: {body}"
    );
    assert_eq!(
        get(&app, &ehr, "bob").await.0,
        StatusCode::FORBIDDEN,
        "the new settings no longer name bob"
    );

    let (change_type, contributions): (String, i64) = sqlx::query_as(
        "SELECT a.change_type, \
                (SELECT count(*) FROM contribution c WHERE c.ehr_id = v.ehr_id) \
         FROM version v JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE v.kind = 'EHR_ACCESS' AND v.ehr_id = $1 AND v.sys_version = 3",
    )
    .bind(uuid::Uuid::parse_str(HELD).expect("an EHR id"))
    .fetch_one(&pool)
    .await
    .expect("the repaired version");
    assert_eq!(change_type, "251", "the repair is a modification");
    assert!(
        contributions >= 3,
        "the repair commits its own contribution"
    );

    let vo = version_uid.split("::").next().expect("the object id");
    assert_eq!(
        trail(&pool, &format!("ehr-access-repair:{vo}"), 1).await,
        [("U".to_owned(), "root".to_owned())]
    );
}

/// The repair is refused for an EHR that is not held, for an unknown EHR, and
/// for settings that do not parse; none of them commits.
#[tokio::test]
async fn the_repair_is_refused_unless_it_mends_a_held_ehr() {
    let (_db, pool, app, svc) = Box::pin(app()).await;
    let fixed = restricted_to(&pool, "carol").await;

    assert!(matches!(
        repair(&svc, OPEN, &fixed).await,
        Err(ServiceError::Conflict(_))
    ));
    assert!(matches!(
        repair(&svc, "66666666-7777-4888-9999-000000000000", &fixed).await,
        Err(ServiceError::NotFound(_))
    ));
    let mut unreadable = fixed.clone();
    unreadable["default_access"] = json!("bogus");
    for settings in [unreadable, json!({ "_type": "OTHER_SCHEME" })] {
        assert!(
            matches!(
                repair(&svc, HELD, &settings).await,
                Err(ServiceError::BadRequest(_))
            ),
            "{settings}"
        );
    }

    let versions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM version WHERE kind = 'EHR_ACCESS' AND ehr_id = ANY($1)",
    )
    .bind(vec![
        uuid::Uuid::parse_str(HELD).expect("an EHR id"),
        uuid::Uuid::parse_str(OPEN).expect("an EHR id"),
    ])
    .fetch_one(&pool)
    .await
    .expect("count the versions");
    assert_eq!(versions, 3, "no refused repair commits");
    assert_eq!(
        get(&app, &format!("/ehr/{HELD}"), "bob").await.0,
        StatusCode::INTERNAL_SERVER_ERROR,
        "the EHR stays held"
    );
}
