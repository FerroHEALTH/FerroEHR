// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit re-reads the party store's revisions in its guarded statement
//! (#6851): a grant withdrawn after the commit's decision and gate read, and
//! before its statement, refuses the commit, which writes nothing. No openEHR
//! spec governs the copies: our own design.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::Value;

use crate::common::{self, BASE, scopes};

/// The Basic users: `bob`, whose scopes the test grants and withdraws, and
/// the administrator.
const USERS: &[(&str, &[&str])] = &[("bob", &[]), ("root", &["ADMIN"])];

/// The users [`common::grant_basic_users`] grants: the administrator alone.
const GRANTED: &[(&str, &[&str])] = &[("root", &["ADMIN"])];

/// A replica over `pool` whose copies no notification refreshes, with RBAC
/// on, running `withdrawn` between a guarded write's gate read and its
/// commit statement while `armed`, once.
async fn replica(
    pool: &sqlx::PgPool,
    armed: Arc<AtomicBool>,
    role: Arc<std::sync::Mutex<Option<VoId>>>,
) -> Router {
    let seam_pool = pool.clone();
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
            .with_binding_mapping(crate::party_binding_http::mapping())
            .with_after_gate_seam(move || {
                let (pool, armed, role) =
                    (seam_pool.clone(), Arc::clone(&armed), Arc::clone(&role));
                async move {
                    if armed.swap(false, Ordering::AcqRel) {
                        let withdrawn = role.lock().expect("the role").take();
                        // A task of its own, outside the request's task-local state, as
                        // another replica's write would be.
                        if let Some(role) = withdrawn {
                            tokio::spawn(async move { scopes::withdraw(&pool, role).await })
                                .await
                                .expect("the withdrawal runs");
                        }
                    }
                }
            }),
    );
    common::grant_basic_users(&svc, pool, GRANTED).await;
    let mut config = AppConfig {
        server: common::server(),
        ..Default::default()
    };
    common::basic_users(&mut config, USERS);
    config.auth.shared.enabled = true;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    common::build_full(config, svc, authz, Observability::default()).await
}

/// `user`'s `POST` of the IPS composition into `ehr` through `app`.
async fn commit(app: &Router, ehr: &str, user: &str) -> (StatusCode, String) {
    common::send_body(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::AUTHORIZATION, common::basic_credential(user))
            .header(header::CONTENT_TYPE, "application/json")
            .header("Prefer", "return=minimal")
            .body(Body::from(common::ips_canonical_composition().to_string()))
            .expect("a request"),
    )
    .await
}

/// A grant withdrawn between a commit's gate read and its statement refuses
/// the commit, and nothing of it is written.
#[tokio::test]
async fn a_grant_withdrawn_between_the_gate_and_the_commit_refuses_it() {
    let (_db, pool) = common::migrated_pool().await;
    let armed = Arc::new(AtomicBool::new(false));
    let role = Arc::new(std::sync::Mutex::new(None));
    let app = replica(&pool, Arc::clone(&armed), Arc::clone(&role)).await;
    let (status, body) = common::send_body(
        &app,
        Request::post(format!("{BASE}/definition/template/adl1.4"))
            .header(header::AUTHORIZATION, common::basic_credential("root"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(Body::from(common::ips_opt_xml()))
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let (status, body) = common::send_body(
        &app,
        Request::post(format!("{BASE}/ehr"))
            .header(header::AUTHORIZATION, common::basic_credential("root"))
            .header("Prefer", "return=representation")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr = serde_json::from_str::<Value>(&body).expect("the EHR")["ehr_id"]["value"]
        .as_str()
        .expect("an EHR id")
        .to_owned();
    let person = scopes::bound(&pool, "bob").await;
    scopes::grant_role(&pool, person, "USER").await;
    let granted = scopes::grant(&pool, person).await;
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "bob commits under his scopes: {body}"
    );
    let compositions = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM version WHERE ehr_id = $1::uuid AND kind = 'COMPOSITION'",
        )
        .bind(&ehr)
        .fetch_one(&pool)
        .await
        .expect("the versions count")
    };
    let before = compositions().await;
    *role.lock().expect("the role") = Some(granted);
    armed.store(true, Ordering::Release);
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert!(
        !armed.load(Ordering::Acquire),
        "the seam ran between the gate read and the commit"
    );
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a commit whose grant was withdrawn after its gate read is refused as \
         access-refreshing: {body}"
    );
    assert_eq!(
        compositions().await,
        before,
        "the refused commit wrote no version"
    );
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "decided again, the commit is refused for the grant withdrawn: {body}"
    );
}
