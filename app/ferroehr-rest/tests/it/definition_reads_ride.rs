// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The definition reads that take the request's confirm reads on their own
//! statement (#6837) still refuse on a stale copy.
//!
//! A replica decides on its copy of the party store's grants, which here no
//! notification refreshes. Each read confirms that copy against the store's
//! revisions its own statement read, so a grant withdrawn in the store
//! refuses the next read though the copy still held it. No openEHR spec
//! governs the copies: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::bootstrap::{GrantElement, Granted, PersonGrant};
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::demographic::precondition::Precondition;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};

use crate::common::{self, BASE};

/// The Basic users: `bob`, whose scopes are granted and withdrawn below, and
/// the administrator.
const USERS: &[(&str, &[&str])] = &[("bob", &[]), ("root", &["ADMIN"])];

/// The users [`common::grant_basic_users`] grants: the administrator alone.
const GRANTED: &[(&str, &[&str])] = &[("root", &["ADMIN"])];

/// The stored query the stored-query reads address.
const STORED: &str = "org.test.ride::compositions";

/// A replica over `pool` whose copies no notification refreshes, with RBAC
/// on.
async fn replica(pool: &sqlx::PgPool) -> Router {
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
            .with_binding_mapping(crate::party_binding_http::mapping()),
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

/// `bob`'s `PERSON`, bound to his Basic login with no grant, committed
/// through a service of its own.
async fn bob(pool: &sqlx::PgPool) -> uuid::Uuid {
    let committer = common::binding_service(pool);
    let (uid, _) =
        crate::party_binding_http::professional_of(&committer, common::BASIC_LOGIN, "bob", "532")
            .await;
    crate::party_binding_http::vo(&uid).0
}

/// A `ROLE` granting `bob`'s `PERSON` the full scopes, committed through a
/// service of its own; its container.
async fn bob_scopes(pool: &sqlx::PgPool, person: uuid::Uuid) -> VoId {
    let committer = common::binding_service(pool);
    common::allowing(&committer, &[Operation::HoldRoles, Operation::HoldScopes]);
    let granted = committer
        .grant_person(&PersonGrant {
            person,
            operation: Operation::HoldScopes,
            elements: common::FULL_SCOPES
                .split_whitespace()
                .map(|scope| GrantElement::Text {
                    code: "scope".to_owned(),
                    text: scope.to_owned(),
                })
                .collect(),
        })
        .await
        .expect("bob's scopes commit");
    match granted {
        Granted::Added { role, .. } => VoId(role),
        other => panic!("bob held no scopes before: {other:?}"),
    }
}

/// Deletes the `ROLE` `role` through a service of its own.
async fn withdraw(pool: &sqlx::PgPool, role: VoId) {
    let uid = format!("{}::{DEFAULT_SYSTEM_ID}::1", role.0);
    Box::pin(
        common::binding_service(pool).party_delete(
            PartyKind::Role,
            role,
            Precondition::parse(
                None,
                ferroehr::versioning::object_version_id::parse_uid_based_id(&uid)
                    .expect("a version uid")
                    .tree(),
            )
            .expect("a precondition"),
            WriteRequest::new(()),
        ),
    )
    .await
    .expect("bob's scopes are withdrawn");
}

/// The status of `user`'s `GET` of `path` through `app`.
async fn get(app: &Router, path: &str, user: &str) -> StatusCode {
    common::send_status(
        app,
        Request::get(format!("{BASE}{path}"))
            .header(header::AUTHORIZATION, common::basic_credential(user))
            .header(header::ACCEPT, "application/json")
            .body(Body::empty())
            .expect("a request"),
    )
    .await
}

/// Each definition read refuses `bob` once his scopes are withdrawn in the
/// store, though the replica's copy still held them.
#[tokio::test]
async fn a_withdrawn_grant_refuses_each_definition_read_on_a_stale_copy() {
    let (_db, pool) = common::migrated_pool().await;
    let app = replica(&pool).await;
    let person = bob(&pool).await;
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
    let template_id =
        common::ips_canonical_composition()["archetype_details"]["template_id"]["value"]
            .as_str()
            .expect("the IPS template id")
            .to_owned();
    let template = format!(
        "/definition/template/adl1.4/{}",
        urlencoding::encode(&template_id)
    );
    let (status, body) = common::send_body(
        &app,
        Request::put(format!("{BASE}/definition/query/{STORED}"))
            .header(header::AUTHORIZATION, common::basic_credential("root"))
            .header(header::CONTENT_TYPE, "text/plain")
            .body(Body::from(
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
            ))
            .expect("a request"),
    )
    .await;
    assert!(status.is_success(), "the stored query: {body}");
    let reads = [
        template.clone(),
        format!("{template}/example"),
        format!("/definition/query/{STORED}"),
        "/definition/query".to_owned(),
    ];
    for path in &reads {
        assert_eq!(
            get(&app, path, "bob").await,
            StatusCode::FORBIDDEN,
            "bob, holding no grant, may not read {path}"
        );
        let scopes = bob_scopes(&pool, person).await;
        assert_eq!(
            get(&app, path, "bob").await,
            StatusCode::OK,
            "bob reads {path} under his scopes"
        );
        withdraw(&pool, scopes).await;
        assert_eq!(
            get(&app, path, "bob").await,
            StatusCode::FORBIDDEN,
            "{path} refuses bob on the replica's stale copy"
        );
    }
}
