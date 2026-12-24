// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET {extensions}/access/reach` (#8287): what the caller's role and
//! scopes reach. It is read from the role gate and the token alone, so any
//! authenticated caller reads their own. No openEHR spec governs it: our own
//! design.

use std::sync::Arc;

use axum::Router;
use ferroehr::config::authz::AuthzConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, EXT};
use crate::smart_http::{config, issuer, token};

/// The reach `credential` reads from `app`.
async fn reach(app: &Router, credential: &str) -> Value {
    let request = common::req("GET", format!("{EXT}/access/reach"))
        .auth(credential)
        .accept("application/json");
    let (status, body) = common::send_json(app, request.build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// An app with the role gate on and a Basic user for each role.
async fn roles_app() -> (testkit::TestDb, Router) {
    let (db, pool) = common::migrated_pool().await;
    let svc = Arc::new(common::binding_service(&pool));
    let mut config = common::api_config(true);
    let users: [(&str, &[&str]); 2] = [("clinician", &["USER"]), ("admin", &["USER", "ADMIN"])];
    common::with_basic_users(&mut config, &svc, &pool, &users).await;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let app = common::build_full(config, svc, authz, Observability::default()).await;
    (db, app)
}

#[tokio::test]
async fn the_admin_role_alone_reaches_the_admin_api_and_the_access_log() {
    let (_db, app) = roles_app().await;
    for (user, administrator) in [("clinician", false), ("admin", true)] {
        let read = reach(&app, &common::basic_credential(user)).await;
        assert_eq!(read["records"], json!(true), "{user}: {read}");
        assert_eq!(
            read["administrator"],
            json!(administrator),
            "{user}: {read}"
        );
        assert_eq!(read["access_log"], json!(administrator), "{user}: {read}");
        assert_eq!(read["barred_templates"], json!([]), "{user}: {read}");
    }
}

/// SMART on openEHR, `master08-scopes.adoc` §Resource Scopes: what a token
/// reaches follows its scopes, and one that names none reaches no record.
#[tokio::test]
async fn the_scopes_of_a_token_bound_what_it_reaches() {
    let issuer = issuer().await;
    let (_db, app) = common::app(config(&issuer.uri(), false)).await;
    let cases = [
        ("openid", [false, false, false, false]),
        ("user/composition-*.r", [true, false, false, false]),
        (
            "user/composition-*.r user/template-*.rs",
            [true, false, false, false],
        ),
        (
            "user/composition-*.r user/template-*.crs",
            [true, false, false, true],
        ),
        (
            "user/composition-*.r __ferroehr.platform",
            [true, true, true, false],
        ),
    ];
    for (scope, [records, administrator, parties, definitions]) in cases {
        let read = reach(&app, &token(&issuer.uri(), scope, &json!({}))).await;
        assert_eq!(read["records"], json!(records), "{scope}: {read}");
        assert_eq!(
            read["administrator"],
            json!(administrator),
            "{scope}: {read}"
        );
        assert_eq!(read["parties"], json!(parties), "{scope}: {read}");
        assert_eq!(read["definitions"], json!(definitions), "{scope}: {read}");
    }
}

#[tokio::test]
async fn an_unauthenticated_caller_is_refused() {
    let (_db, app) = roles_app().await;
    let request = common::req("GET", format!("{EXT}/access/reach")).build();
    let (status, _body) = common::send_body(&app, request).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
