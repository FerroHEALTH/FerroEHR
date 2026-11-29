// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit checks the access fences of the parties its decision read in its
//! guarded statement (#6851, #6854): a grant withdrawn after the commit's
//! decision and gate read, and before its statement, refuses the commit,
//! which writes nothing, where the party and clinical domains share a
//! database and where they are separate databases. A decision taken after
//! the fence passes it. No openEHR spec governs the copies: our own design.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::db::domain::{Domain, DomainPools};
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::Value;
use sqlx::PgPool;

use crate::common::{self, BASE, scopes};

/// The Basic users: `bob`, whose scopes the test grants and withdraws, and
/// the administrator.
const USERS: &[(&str, &[&str])] = &[("bob", &[]), ("root", &["ADMIN"])];

/// The users [`common::grant_basic_users`] grants: the administrator alone.
const GRANTED: &[(&str, &[&str])] = &[("root", &["ADMIN"])];

/// A replica over `pools` whose copies no notification refreshes, with RBAC
/// on, running between a guarded write's gate read and its commit statement,
/// while `armed` and once, the withdrawal of the `ROLE` in `role` by a service
/// of its own over the party pool, answered as a request that changed the
/// copies is ([`FerroEhrService::answer_fences`]).
async fn replica(
    pools: &DomainPools,
    armed: Arc<AtomicBool>,
    role: Arc<std::sync::Mutex<Option<VoId>>>,
) -> (Router, Arc<FerroEhrService>) {
    let party = pools.party.clone();
    let answering: Arc<OnceLock<Arc<FerroEhrService>>> = Arc::default();
    let answer = Arc::clone(&answering);
    let svc = Arc::new(
        FerroEhrService::new(pools)
            .with_binding_mapping(crate::party_binding_http::mapping())
            .with_after_gate_seam(move || {
                let (party, armed, role, answer) = (
                    party.clone(),
                    Arc::clone(&armed),
                    Arc::clone(&role),
                    Arc::clone(&answer),
                );
                async move {
                    if armed.swap(false, Ordering::AcqRel) {
                        let withdrawn = role.lock().expect("the role").take();
                        // A task of its own, outside the request's task-local state, as
                        // another replica's write would be.
                        if let Some(role) = withdrawn {
                            tokio::spawn(async move {
                                scopes::withdraw(&party, role).await;
                                answer
                                    .get()
                                    .expect("the replica")
                                    .answer_fences()
                                    .await
                                    .expect("the fences hold");
                            })
                            .await
                            .expect("the withdrawal runs");
                        }
                    }
                }
            }),
    );
    answering.set(Arc::clone(&svc)).expect("set once");
    svc.prepare_fences().await.expect("the fences prepare");
    common::grant_basic_users(&svc, &pools.party, GRANTED).await;
    let mut config = AppConfig {
        server: common::server(),
        ..Default::default()
    };
    common::basic_users(&mut config, USERS);
    config.auth.shared.enabled = true;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let app = common::build_full(config, Arc::clone(&svc), authz, Observability::default()).await;
    (app, svc)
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

/// The administrator's template upload and EHR through `app`; the EHR's id.
async fn ehr_of(app: &Router) -> String {
    let (status, body) = common::send_body(
        app,
        Request::post(format!("{BASE}/definition/template/adl1.4"))
            .header(header::AUTHORIZATION, common::basic_credential("root"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(Body::from(common::ips_opt_xml()))
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let (status, body) = common::send_body(
        app,
        Request::post(format!("{BASE}/ehr"))
            .header(header::AUTHORIZATION, common::basic_credential("root"))
            .header("Prefer", "return=representation")
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    serde_json::from_str::<Value>(&body).expect("the EHR")["ehr_id"]["value"]
        .as_str()
        .expect("an EHR id")
        .to_owned()
}

/// The COMPOSITION versions `ehr` holds in the clinical database `clinical`.
async fn compositions(clinical: &PgPool, ehr: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM version WHERE ehr_id = $1::uuid AND kind = 'COMPOSITION'",
    )
    .bind(ehr)
    .fetch_one(clinical)
    .await
    .expect("the versions count")
}

/// A grant withdrawn between a commit's gate read and its statement refuses
/// the commit over `pools`, and nothing of it is written; the request decided
/// again is refused, and a grant given after the fence admits a commit the
/// fence does not refuse.
async fn withdrawn_between_the_gate_and_the_commit(pools: &DomainPools) {
    let armed = Arc::new(AtomicBool::new(false));
    let role = Arc::new(std::sync::Mutex::new(None));
    let (app, _svc) = replica(pools, Arc::clone(&armed), Arc::clone(&role)).await;
    let ehr = ehr_of(&app).await;
    let person = scopes::bound(&pools.party, "bob").await;
    scopes::grant_role(&pools.party, person, "USER").await;
    let granted = scopes::grant(&pools.party, person).await;
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "bob commits under his scopes: {body}"
    );
    let before = compositions(&pools.clinical, &ehr).await;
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
        compositions(&pools.clinical, &ehr).await,
        before,
        "the refused commit wrote no version"
    );
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "decided again, the commit is refused for the grant withdrawn: {body}"
    );
    scopes::grant(&pools.party, person).await;
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "a decision on a revision newer than bob's fence passes it: {body}"
    );
}

/// Party and clinical domains in one database: the party commit raises the
/// fence through the clinical door in its own transaction.
#[tokio::test]
async fn a_grant_withdrawn_between_the_gate_and_the_commit_refuses_it() {
    let (_db, pool) = common::migrated_pool().await;
    Box::pin(withdrawn_between_the_gate_and_the_commit(
        &DomainPools::from_shared(&pool),
    ))
    .await;
}

/// Party and clinical domains in separate databases: the service copies the
/// fence into the clinical database before the withdrawal answers.
#[tokio::test]
async fn a_grant_withdrawn_between_the_gate_and_the_commit_refuses_it_across_databases() {
    let (_clinical_db, clinical) = common::migrated_pool().await;
    let (_party_db, party) = common::migrated_pool().await;
    Box::pin(withdrawn_between_the_gate_and_the_commit(&DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical, Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party, Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical, Domain::Audit),
    }))
    .await;
}
