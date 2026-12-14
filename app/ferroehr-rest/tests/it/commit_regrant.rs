// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit checks the access fences of the parties its decision read in its
//! guarded statement (#6851, #6854): a grant withdrawn after the commit's
//! decision and gate read, and before its statement, refuses the commit,
//! which writes nothing, where the party and clinical domains share a
//! database and where they are separate databases. Where they share one, a
//! create reads no gate read and its statement finds the copies behind, so
//! it is decided again and refused at once (#7664). A decision taken after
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

/// Where a guarded write runs the withdrawal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    /// Between its gate read and its commit statement, answered as a request
    /// that changed the copies is ([`FerroEhrService::answer_fences`]).
    Gate,
    /// Between its statements in its transaction and the fence check before
    /// its commit, the fences copied and not waited for, since the write's
    /// own transaction is what the answer would wait on.
    CommitCheck,
}

/// A replica over `pools` whose copies no notification refreshes, with RBAC
/// on, running at `at` in a guarded write, while `armed` and once, the
/// withdrawal of the `ROLE` in `role` by a service of its own over the party
/// pool.
async fn replica(
    pools: &DomainPools,
    armed: Arc<AtomicBool>,
    role: Arc<std::sync::Mutex<Option<VoId>>>,
    at: At,
) -> (Router, Arc<FerroEhrService>) {
    let party = pools.party.clone();
    let answering: Arc<OnceLock<Arc<FerroEhrService>>> = Arc::default();
    let answer = Arc::clone(&answering);
    let step = move || {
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
                        let replica = answer.get().expect("the replica");
                        match at {
                            At::Gate => replica.answer_fences().await.expect("the fences hold"),
                            At::CommitCheck => {
                                replica.raise_fences().await.expect("the fences copied");
                            }
                        }
                    })
                    .await
                    .expect("the withdrawal runs");
                }
            }
        }
    };
    let base =
        FerroEhrService::new(pools).with_binding_mapping(crate::party_binding_http::mapping());
    let svc = Arc::new(match at {
        At::Gate => base.with_after_gate_seam(step),
        At::CommitCheck => base.with_before_commit_check_seam(step),
    });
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

/// `user`'s `POST` of a CONTRIBUTION of the IPS composition into `ehr`
/// through `app`, its committer the placeholder naming `user` under the
/// Basic users' `issuer`.
async fn contribute(app: &Router, ehr: &str, user: &str, issuer: &str) -> (StatusCode, String) {
    let creation = serde_json::json!({
        "_type": "DV_CODED_TEXT",
        "value": "creation",
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": "249" }
    });
    // The placeholder naming the caller: the server writes who committed.
    let committer = serde_json::json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": user }] });
    let body = serde_json::json!({
        "uid": { "_type": "HIER_OBJECT_ID", "value": uuid::Uuid::now_v7().to_string() },
        "versions": [{
            "data": common::ips_canonical_composition(),
            "lifecycle_state": {
                "_type": "DV_CODED_TEXT",
                "value": "complete",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "532" }
            },
            "commit_audit": { "change_type": creation, "committer": committer }
        }],
        "audit": { "change_type": creation, "committer": committer }
    });
    common::send_body(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/contribution"))
            .header(header::AUTHORIZATION, common::basic_credential(user))
            .header(header::CONTENT_TYPE, "application/json")
            .header("Prefer", "return=minimal")
            .body(Body::from(body.to_string()))
            .expect("a request"),
    )
    .await
}

/// Which write a test sends.
#[derive(Clone, Copy)]
enum Through {
    /// A COMPOSITION `POST`.
    Composition,
    /// A CONTRIBUTION `POST` of one COMPOSITION.
    Contribution,
}

/// `user`'s write `through` into `ehr` via `app`, a Basic user of `issuer`.
async fn write(
    app: &Router,
    ehr: &str,
    (user, issuer): (&str, &str),
    through: Through,
) -> (StatusCode, String) {
    match through {
        Through::Composition => commit(app, ehr, user).await,
        Through::Contribution => contribute(app, ehr, user, issuer).await,
    }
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
    let (app, svc) = replica(pools, Arc::clone(&armed), Arc::clone(&role), At::Gate).await;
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
    assert!(
        svc.grants().fence_state().is_some(),
        "a party's refusal keeps the replica's fence key, so other writes go on"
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

/// The access-log entries of a granted create in `ehr`, read on `pool`.
async fn granted_creates(pool: &PgPool, ehr: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_record \
         WHERE ehr_id = $1::uuid AND action_code = 'C' AND result_code = 'granted'",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the access log")
}

/// Party and clinical domains in one database, where a create's guarded
/// statement reads the party store's revisions itself (#7664): a grant
/// withdrawn after the create was decided and before that statement refuses
/// the create, which writes nothing and records no commit, and the request,
/// decided again, answers `403` at once.
#[tokio::test]
async fn a_grant_withdrawn_before_the_statement_refuses_the_create_and_writes_nothing() {
    let (_db, pool) = common::migrated_pool().await;
    let pools = DomainPools::from_shared(&pool);
    let armed = Arc::new(AtomicBool::new(false));
    let role = Arc::new(std::sync::Mutex::new(None));
    let (app, _svc) = replica(&pools, Arc::clone(&armed), Arc::clone(&role), At::Gate).await;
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
    let recorded = granted_creates(&pool, &ehr).await;
    *role.lock().expect("the role") = Some(granted);
    armed.store(true, Ordering::Release);
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert!(
        !armed.load(Ordering::Acquire),
        "the seam ran between the decision and the statement"
    );
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the create is decided again and refused for the grant withdrawn: {body}"
    );
    assert_eq!(
        compositions(&pools.clinical, &ehr).await,
        before,
        "the refused create wrote no version"
    );
    assert_eq!(
        granted_creates(&pool, &ehr).await,
        recorded,
        "the refused create recorded no commit"
    );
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

/// A grant another replica withdrew before a commit, which this replica's copy
/// has not seen, is found by the commit's gate read where the party and
/// clinical domains share a database (#6838): the commit rides on the copy as
/// it stands, its gate read selects the party store's revisions, and the run
/// is dropped before its guarded statement, so the request decided again is
/// refused and nothing is written. A riding commit that wrote is the answer
/// and writes once.
#[tokio::test]
async fn a_grant_withdrawn_before_a_riding_commit_is_found_by_its_gate_read() {
    let (_db, pool) = common::migrated_pool().await;
    let pools = DomainPools::from_shared(&pool);
    let (app, svc) = replica(&pools, Arc::default(), Arc::default(), At::Gate).await;
    let ehr = ehr_of(&app).await;
    let person = scopes::bound(&pools.party, "bob").await;
    scopes::grant_role(&pools.party, person, "USER").await;
    let granted = scopes::grant(&pools.party, person).await;
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(status, StatusCode::CREATED, "bob commits: {body}");
    let before = compositions(&pools.clinical, &ehr).await;
    assert_eq!(before, 1, "the commit wrote one version");
    scopes::withdraw(&pools.party, granted).await;
    svc.answer_fences().await.expect("the fences hold");
    let (status, body) = commit(&app, &ehr, "bob").await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the commit decided on the copy before the withdrawal is decided again: {body}"
    );
    assert_eq!(
        compositions(&pools.clinical, &ehr).await,
        before,
        "the dropped run wrote no version"
    );
}

/// A grant withdrawn after a guarded write's statements in its transaction
/// and before the fence check ahead of its commit refuses the write over
/// `pools`, and nothing of it is written: the check, not the guarded
/// statement, sees the fence. The access delay puts every commit in a
/// transaction.
async fn withdrawn_before_the_commit_check(pools: &DomainPools, through: Through) {
    let armed = Arc::new(AtomicBool::new(false));
    let role = Arc::new(std::sync::Mutex::new(None));
    let (app, svc) = replica(
        pools,
        Arc::clone(&armed),
        Arc::clone(&role),
        At::CommitCheck,
    )
    .await;
    svc.put_policy_register(
        ferroehr::policy_register::Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
    )
    .await
    .expect("the access delay on");
    let ehr = ehr_of(&app).await;
    let person = scopes::bound(&pools.party, "bob").await;
    scopes::grant_role(&pools.party, person, "USER").await;
    let granted = scopes::grant(&pools.party, person).await;
    let issuer = svc.basic_issuer().to_owned();
    let (status, body) = write(&app, &ehr, ("bob", &issuer), through).await;
    assert_eq!(status, StatusCode::CREATED, "bob commits: {body}");
    let before = compositions(&pools.clinical, &ehr).await;
    *role.lock().expect("the role") = Some(granted);
    armed.store(true, Ordering::Release);
    let (status, body) = write(&app, &ehr, ("bob", &issuer), through).await;
    assert!(
        !armed.load(Ordering::Acquire),
        "the seam ran before the commit check"
    );
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "the check before the commit refuses it as access-refreshing: {body}"
    );
    assert_eq!(
        compositions(&pools.clinical, &ehr).await,
        before,
        "the refused commit wrote no version"
    );
}

/// One database: the commit check refuses a write its guarded statement let
/// through.
#[tokio::test]
async fn a_grant_withdrawn_before_the_commit_check_refuses_it() {
    let (_db, pool) = common::migrated_pool().await;
    Box::pin(withdrawn_before_the_commit_check(
        &DomainPools::from_shared(&pool),
        Through::Composition,
    ))
    .await;
}

/// A CONTRIBUTION: the commit check of its transaction refuses it too.
#[tokio::test]
async fn a_grant_withdrawn_before_a_contributions_commit_check_refuses_it() {
    let (_db, pool) = common::migrated_pool().await;
    Box::pin(withdrawn_before_the_commit_check(
        &DomainPools::from_shared(&pool),
        Through::Contribution,
    ))
    .await;
}

/// Separate databases: the commit check refuses it once the fence is copied.
#[tokio::test]
async fn a_grant_withdrawn_before_the_commit_check_refuses_it_across_databases() {
    let (_clinical_db, clinical) = common::migrated_pool().await;
    let (_party_db, party) = common::migrated_pool().await;
    Box::pin(withdrawn_before_the_commit_check(
        &DomainPools {
            clinical: ferroehr::db::domain_pool_from(&clinical, Domain::Clinical),
            party: ferroehr::db::domain_pool_from(&party, Domain::Party),
            audit: ferroehr::db::domain_pool_from(&clinical, Domain::Audit),
        },
        Through::Composition,
    ))
    .await;
}

/// A grant withdrawn after a recorded clinical write's decision and before
/// its fence check refuses the write, here a stored query, and nothing of it
/// is written; a grant given after the fence admits the next one.
async fn withdrawn_before_a_recorded_write(pools: &DomainPools) {
    let armed = Arc::new(AtomicBool::new(false));
    let role: Arc<std::sync::Mutex<Option<VoId>>> = Arc::default();
    let copier: Arc<OnceLock<Arc<FerroEhrService>>> = Arc::default();
    let party = pools.party.clone();
    let seam = {
        let (armed, role, copier) = (Arc::clone(&armed), Arc::clone(&role), Arc::clone(&copier));
        move || {
            let (party, armed, role, copier) = (
                party.clone(),
                Arc::clone(&armed),
                Arc::clone(&role),
                Arc::clone(&copier),
            );
            async move {
                let withdrawn = if armed.swap(false, Ordering::AcqRel) {
                    role.lock().expect("the role").take()
                } else {
                    None
                };
                if let Some(role) = withdrawn {
                    // NOTE: our own design (#6851), the withdrawal's answer would wait for this
                    // write's transaction, so the seam raises the fence without waiting.
                    tokio::spawn(async move {
                        scopes::withdraw(&party, role).await;
                        copier
                            .get()
                            .expect("the replica")
                            .raise_fences()
                            .await
                            .expect("the fences are copied");
                    })
                    .await
                    .expect("the withdrawal runs");
                }
            }
        }
    };
    let svc = Arc::new(
        FerroEhrService::new(pools)
            .with_binding_mapping(crate::party_binding_http::mapping())
            .with_before_fence_check_seam(seam),
    );
    copier.set(Arc::clone(&svc)).expect("set once");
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
    let person = scopes::bound(&pools.party, "bob").await;
    scopes::grant_role(&pools.party, person, "ADMIN").await;
    let granted = scopes::grant(&pools.party, person).await;
    let store = |app: Router, name: &'static str| async move {
        common::send_body(
            &app,
            Request::put(format!("{BASE}/definition/query/org.example::{name}"))
                .header(header::AUTHORIZATION, common::basic_credential("bob"))
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("SELECT e/ehr_id/value FROM EHR e"))
                .expect("a request"),
        )
        .await
    };
    let stored = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM stored_query")
            .fetch_one(&pools.clinical)
            .await
            .expect("the stored query count")
    };
    let (status, body) = store(app.clone(), "first").await;
    assert_eq!(status, StatusCode::OK, "bob stores a query: {body}");
    let before = stored().await;
    *role.lock().expect("the role") = Some(granted);
    armed.store(true, Ordering::Release);
    let (status, body) = store(app.clone(), "second").await;
    assert!(
        !armed.load(Ordering::Acquire),
        "the seam ran before the fence check"
    );
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a stored query whose grant was withdrawn before its commit is refused: {body}"
    );
    assert_eq!(stored().await, before, "the refused write stored nothing");
    scopes::grant(&pools.party, person).await;
    let (status, body) = store(app, "third").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "decided after the fence, the next write passes it: {body}"
    );
}

/// One database: the fence check of a recorded write refuses it.
#[tokio::test]
async fn a_grant_withdrawn_before_a_recorded_write_refuses_it() {
    let (_db, pool) = common::migrated_pool().await;
    Box::pin(withdrawn_before_a_recorded_write(
        &DomainPools::from_shared(&pool),
    ))
    .await;
}

/// Separate databases: the fence check of a recorded write refuses it.
#[tokio::test]
async fn a_grant_withdrawn_before_a_recorded_write_refuses_it_across_databases() {
    let (_clinical_db, clinical) = common::migrated_pool().await;
    let (_party_db, party) = common::migrated_pool().await;
    Box::pin(withdrawn_before_a_recorded_write(&DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical, Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party, Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical, Domain::Audit),
    }))
    .await;
}

/// Whether `change`, run on the party pool `party`, raised an access fence,
/// and whether it noted the change for its request's answer
/// ([`ferroehr::party_binding::fence::tracking`]).
async fn raised_and_noted<F: Future>(party: &PgPool, change: F) -> (bool, bool) {
    let raised = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(revision), 0)::bigint FROM access_fence_party",
        )
        .fetch_one(party)
        .await
        .expect("the fence revisions")
    };
    let before = raised().await;
    let (_, noted) = ferroehr::party_binding::fence::tracking(change).await;
    (raised().await > before, noted)
}

/// Every binding write path that raises an access fence notes the change,
/// so its request answers only once the fence holds: a forgotten note fails
/// here.
#[tokio::test]
async fn every_path_that_raises_a_fence_notes_its_change() {
    let (_db, pool) = common::migrated_pool().await;
    let party = DomainPools::from_shared(&pool).party;
    let mut person = None;
    let (raised, noted) = raised_and_noted(&party, async {
        person = Some(scopes::bound(&pool, "carol").await);
    })
    .await;
    assert!(
        raised && noted,
        "a PERSON bound to a login: raised {raised}, noted {noted}"
    );
    let person = person.expect("the PERSON");
    let mut role = None;
    let (raised, noted) = raised_and_noted(&party, async {
        role = Some(scopes::grant(&pool, person).await);
    })
    .await;
    assert!(
        raised && noted,
        "a ROLE granting scopes: raised {raised}, noted {noted}"
    );
    let (raised, noted) = raised_and_noted(&party, async {
        scopes::grant_role(&pool, person, "USER").await;
    })
    .await;
    assert!(
        raised && noted,
        "a ROLE granting a role: raised {raised}, noted {noted}"
    );
    let role = role.expect("the ROLE");
    let (raised, noted) = raised_and_noted(&party, scopes::withdraw(&pool, role)).await;
    assert!(
        raised && noted,
        "a ROLE withdrawn: raised {raised}, noted {noted}"
    );
    let (raised, noted) = raised_and_noted(&party, async {
        ferroehr::party_binding::fill::refill(
            &party,
            &crate::party_binding_http::mapping(),
            std::time::Duration::from_secs(1),
        )
        .await
        .expect("the refill");
    })
    .await;
    assert!(raised && noted, "a refill: raised {raised}, noted {noted}");
}
