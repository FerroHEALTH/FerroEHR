// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the SMART on openEHR surface: the discovery
//! document built from the issuer's metadata, with its absolute `baseUrl`s
//! (master04 §Services: "Absolute URL to the root of the API `*(required)*`")
//! and the capabilities the server enforces, and the route requirements of the
//! template, AQL and composition families (master08 §Resource Scopes), with the
//! `ehrId` launch context a `patient/` grant is confined to (master07 §Context
//! Selection).
use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stub_server::MockServer;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use ferroehr_rest::config::AppConfig;

use crate::common;
use crate::common::send_body;

const BASE: &str = "/ferroehr/rest/openehr/v1";
const EXT: &str = "/ferroehr/rest/extensions/v1";

/// A version id no store here holds.
const NO_COMPOSITION: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f90::ferroehr::1";
const AUDIENCE: &str = "ferroehr";
const DISCOVERY: &str = "/ferroehr/rest/.well-known/smart-configuration";

/// An authorization server serving its RFC 8414 metadata and the committed test
/// key set, advertising flows and methods the discovery document must filter.
pub(crate) async fn issuer() -> MockServer {
    let server = MockServer::start().await;
    let uri = server.uri();
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-authorization-server"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": uri,
            "jwks_uri": format!("{uri}/jwks"),
            "authorization_endpoint": format!("{uri}/authorize"),
            "token_endpoint": format!("{uri}/token"),
            // master06 §Deprecated Flows: the implicit and password grants
            // must never reach the document.
            "grant_types_supported": ["authorization_code", "client_credentials", "implicit", "password"],
            "token_endpoint_auth_methods_supported": ["client_secret_basic", "private_key_jwt"],
            "response_types_supported": ["code"],
            "code_challenge_methods_supported": ["plain", "S256"],
            "scopes_supported": ["openid", "patient/composition-*.r"],
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/jwks"))
        .respond_with(ResponseTemplate::new(200).set_body_string(include_str!(
            "../../../../docs/conformance/party/smart/jwks.json"
        )))
        .mount(&server)
        .await;
    server
}

/// The configuration trusting `issuer`, its discovery document served when
/// `smart_enabled`.
pub(crate) fn config(issuer: &str, smart_enabled: bool) -> AppConfig {
    let mut cfg = AppConfig {
        auth: common::trusting(vec![common::entry(issuer, AUDIENCE)]),
        ..common::api_config(false)
    };
    cfg.auth.smart.discovery = smart_enabled;
    cfg.public_root = Some(
        ferroehr::config::server::PublicRoot::new("https://cdr.example.com", "")
            .expect("a public root"),
    );
    cfg
}

/// A server with authentication off.
async fn open_app() -> (testkit::TestDb, Router) {
    let mut cfg = common::api_config(false);
    BASE.clone_into(&mut cfg.api.base_path);
    common::app(cfg).await
}

fn get(uri: &str, credential: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::ACCEPT, "application/json");
    if let Some(credential) = credential {
        builder = builder.header(header::AUTHORIZATION, credential);
    }
    builder.body(Body::empty()).unwrap()
}

/// A bearer token of `issuer` granting `scope`, with `extra` claims.
pub(crate) fn token(issuer: &str, scope: &str, extra: &Value) -> String {
    let mut claims = json!({
        "sub": "alice",
        "iss": issuer,
        "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600,
        "scope": scope,
    });
    for (key, value) in extra.as_object().expect("object") {
        claims[key] = value.clone();
    }
    common::bearer(&claims)
}

fn capabilities(doc: &Value) -> Vec<&str> {
    doc["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

// ── discovery ─────────────────────────────────────────────────────────────────

/// The document's `baseUrl` hangs off the one public URL of `[server]`, after
/// the mount path the server serves every route under (#5465).
#[tokio::test]
async fn discovery_names_the_base_url_under_the_server_s_public_url_and_mount_path() {
    let issuer = issuer().await;
    let mut config = config(&issuer.uri(), true);
    let server = ferroehr::config::server::ServerConfig {
        shared: ferrohealth_server::section::ServerSection {
            base_path: ferrohealth_server::section::BasePath::new("/ehr").expect("a mount path"),
            ..config.server.clone()
        },
        public_base_url: Some(ferrohealth_secret::secret_url::SecretUrl::new(
            "https://gw.example/cdr",
        )),
    };
    config.public_root = server.public_root();
    config.server = server.shared;
    let (_pg, app) = common::app(config).await;
    let (status, doc) = common::send_json(&app, get(&format!("/ehr{DISCOVERY}"), None)).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    assert_eq!(
        doc["services"]["org.openehr.rest"]["baseUrl"],
        format!("https://gw.example/cdr/ehr{BASE}")
    );
}

#[tokio::test]
async fn discovery_serves_absolute_base_urls_and_the_enforced_capabilities() {
    let issuer = issuer().await;
    let (_pg, app) = common::app(config(&issuer.uri(), true)).await;
    let (status, doc) = common::send_json(&app, get(DISCOVERY, None)).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    let base = doc["services"]["org.openehr.rest"]["baseUrl"]
        .as_str()
        .expect("baseUrl");
    assert!(
        base.starts_with("https://cdr.example.com/"),
        "master04 §Services: baseUrl is an Absolute URL — got {base}"
    );
    let caps = capabilities(&doc);
    assert!(caps.contains(&"openehr-permission-v1"), "{caps:?}");
    assert!(caps.contains(&"context-openehr-ehr"), "{caps:?}");
    assert!(
        caps.contains(&"ferroehr-restriction-binds-system"),
        "a product reads that every restriction binds a system caller: {caps:?}"
    );
    assert!(caps.contains(&"permission-user"), "{caps:?}");
    assert!(
        caps.contains(&"permission-patient"),
        "a trusted issuer's patient context counts: {caps:?}"
    );
    assert_eq!(doc["token_endpoint"], format!("{}/token", issuer.uri()));
}

/// SMART App Launch 2.2.0, Conformance, §Metadata: the document names only
/// the `authorization_code` and `client_credentials` grants (master06
/// §Deprecated Flows refuses the implicit and password grants), carries `S256`
/// and never `plain`, and lists the scopes the server honours, never the
/// issuer's own list.
#[tokio::test]
async fn discovery_drops_deprecated_flows_plain_pkce_and_the_issuer_s_scopes() {
    let issuer = issuer().await;
    let (_pg, app) = common::app(config(&issuer.uri(), true)).await;
    let (_status, doc) = common::send_json(&app, get(DISCOVERY, None)).await;
    assert_eq!(
        doc["grant_types_supported"],
        json!(["authorization_code", "client_credentials"])
    );
    assert_eq!(doc["code_challenge_methods_supported"], json!(["S256"]));
    let scopes: Vec<&str> = doc["scopes_supported"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !scopes.contains(&"patient/composition-*.r"),
        "the issuer's patient scope is not honoured without a bound issuer: {scopes:?}"
    );
}

#[tokio::test]
async fn a_bound_issuer_declares_patient_permission() {
    let issuer = issuer().await;
    let (_pg, app) = common::app(config(&issuer.uri(), true)).await;
    let (_status, doc) = common::send_json(&app, get(DISCOVERY, None)).await;
    assert!(capabilities(&doc).contains(&"permission-patient"));
}

/// Beside another trusted issuer, the document describes the one
/// `described_issuer` names, and carries that issuer's authorization and
/// token endpoints (SMART App Launch 2.2.0, Conformance, §Metadata).
#[tokio::test]
async fn discovery_describes_the_named_issuer_beside_another() {
    let machines = issuer().await;
    let persons = issuer().await;
    let mut cfg = config(&persons.uri(), true);
    cfg.auth.shared = common::trusting(vec![
        ferrohealth_smart::config::IssuerEntry {
            ..common::entry(&machines.uri(), AUDIENCE)
        },
        common::entry(&persons.uri(), AUDIENCE),
    ])
    .shared;
    cfg.auth.shared.described_issuer = Some(common::name_of(&persons.uri()));
    let (_pg, app) = common::app(cfg).await;
    let (status, doc) = common::send_json(&app, get(DISCOVERY, None)).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    assert_eq!(
        doc["authorization_endpoint"],
        format!("{}/authorize", persons.uri())
    );
    assert_eq!(doc["token_endpoint"], format!("{}/token", persons.uri()));
}

#[tokio::test]
async fn discovery_absent_when_disabled() {
    let issuer = issuer().await;
    let (_pg, app) = common::app(config(&issuer.uri(), false)).await;
    let (status, _b) = send_body(&app, get(DISCOVERY, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "zero wire drift when off");
}

// ── the route requirements ───────────────────────────────────────────────────

/// master08 §Resource Scopes: a token granting no `template-` scope is refused
/// the template family, one granting it is served.
#[tokio::test]
async fn the_template_family_needs_a_template_grant() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = common::app(config(&uri, false)).await;
    let list = format!("{BASE}/definition/template/adl1.4");
    let (status, body) =
        send_body(&app, get(&list, Some(&token(&uri, "openid", &json!({}))))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = send_body(
        &app,
        get(&list, Some(&token(&uri, "user/template-*.r", &json!({})))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// master08 §Resource Scopes: a token granting no `aql-` search is refused an
/// ad hoc query.
#[tokio::test]
async fn the_query_family_needs_an_aql_grant() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = common::app(config(&uri, false)).await;
    let query = |credential: &str| {
        common::req("POST", format!("{BASE}/query/aql"))
            .auth(credential)
            .json(r#"{"q": "SELECT e/ehr_id/value FROM EHR e"}"#)
            .build()
    };
    let (status, body) =
        send_body(&app, query(&token(&uri, "user/template-*.r", &json!({})))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = send_body(
        &app,
        query(&token(
            &uri,
            "user/aql-*.s user/composition-*.r",
            &json!({}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Another patient's EHR, which the store holds, so refusing it is the
/// evaluator's step 0: an EHR the store does not hold answers `404` (#5623).
const OTHER_EHR: &str = "0b8f7c5e-0000-4000-8000-000000000001";

/// Create the EHR `ehr_id` in `db`.
async fn seed_ehr(db: &testkit::TestDb, ehr_id: &str) {
    let svc = ferroehr::service::FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&db.pool()),
    );
    Box::pin(svc.create_ehr_with_id_meta(
        ehr_id.parse().expect("an EHR id"),
        ferroehr::service::version_update::WriteRequest::new(None),
    ))
    .await
    .expect("the EHR is created");
}

/// master07 §Context Selection and master08 §Resource Scopes: a `patient/`
/// query grant of a bound issuer runs only within the launch context's EHR,
/// named by the single-EHR `ehr_id`; a query naming no EHR is refused.
#[tokio::test]
async fn a_patient_query_grant_runs_within_the_launch_context_ehr_alone() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (pg, app) = common::app(config(&uri, false)).await;
    let launched = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
    seed_ehr(&pg, OTHER_EHR).await;
    let scopes = "patient/aql-*.s patient/composition-*.r";
    let credential = token(&uri, scopes, &json!({ "ehrId": launched }));
    let query = |ehr: Option<&str>| {
        let q = "SELECT%20e/ehr_id/value%20FROM%20EHR%20e";
        let uri = ehr.map_or_else(
            || format!("{BASE}/query/aql?q={q}"),
            |ehr| format!("{BASE}/query/aql?q={q}&ehr_id={ehr}"),
        );
        get(&uri, Some(&credential))
    };
    let (status, body) = send_body(&app, query(None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = send_body(&app, query(Some(OTHER_EHR))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "another EHR: {body}");
    let (status, _body) = send_body(&app, query(Some(launched))).await;
    assert_ne!(
        status,
        StatusCode::FORBIDDEN,
        "the launch context's EHR is reached"
    );
}

/// master07 §Context Selection and master08 §Resource Scopes: a `patient/`
/// grant of a bound issuer reaches the launch context's EHR on a route that
/// names it by `{ehr_id}`, a released operation and an extension alike, and is
/// refused another EHR. The API is nested under the base path, so this pins
/// that the `{ehr_id}` segment is read from the full request path.
#[tokio::test]
async fn a_patient_grant_reaches_the_launch_context_ehr_on_its_routes() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (pg, app) = common::app(config(&uri, false)).await;
    let launched = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
    let other = OTHER_EHR;
    seed_ehr(&pg, other).await;
    let credential = token(
        &uri,
        "patient/composition-*.r",
        &json!({ "ehrId": launched }),
    );
    let notices = format!("/composition/{NO_COMPOSITION}/notices");
    for (base, route) in [(BASE, ""), (BASE, "/ehr_status"), (EXT, notices.as_str())] {
        let (status, body) = send_body(
            &app,
            get(&format!("{base}/ehr/{launched}{route}"), Some(&credential)),
        )
        .await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "GET /ehr/{{ehr_id}}{route} of the launch context's EHR: {body}"
        );
        let (status, body) = send_body(
            &app,
            get(&format!("{base}/ehr/{other}{route}"), Some(&credential)),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "GET /ehr/{{ehr_id}}{route} of another EHR: {body}"
        );
    }
}

/// A `user/` grant reaches the EHR-scoped extension routes, which name their EHR only by the `{ehr_id}` segment.
#[tokio::test]
async fn a_user_grant_reaches_an_extension_route_of_an_ehr() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = common::app(config(&uri, false)).await;
    let ehr = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
    let (status, body) = send_body(
        &app,
        get(
            &format!("{EXT}/ehr/{ehr}/composition/{NO_COMPOSITION}/notices"),
            Some(&token(&uri, "user/composition-*.r", &json!({}))),
        ),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
    assert_ne!(status, StatusCode::UNAUTHORIZED, "{body}");
}

/// A COMPOSITION whose template the caller's grant does not cover is
/// refused once its template is known, with the RFC 6750 §3.1
/// `insufficient_scope` challenge a route's refusal carries (#6146).
#[tokio::test]
async fn a_composition_its_grant_does_not_cover_carries_the_insufficient_scope_challenge() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (pg, app) = common::app(config(&uri, false)).await;
    let ehr = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
    seed_ehr(&pg, ehr).await;
    let credential = token(&uri, "user/composition-another.template.v1.c", &json!({}));
    let req = Request::builder()
        .method("POST")
        .uri(format!("{BASE}/ehr/{ehr}/composition"))
        .header(header::ACCEPT, "application/json")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, &credential)
        .body(Body::from(common::ips_canonical_composition().to_string()))
        .unwrap();
    let (status, headers, body) = common::send(&app, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let challenge = headers
        .get(header::WWW_AUTHENTICATE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        challenge.contains(r#"error="insufficient_scope""#),
        "{challenge}"
    );
}

/// With authentication off there is no credential, so there is no scope to
/// check: the operator's explicit choice, which a gate that refused every
/// request would make unusable.
#[tokio::test]
async fn authentication_off_leaves_the_families_ungated() {
    let (_pg, app) = open_app().await;
    let (status, body) = send_body(
        &app,
        get(&format!("{BASE}/definition/template/adl1.4"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// ── an unserved method ───────────────────────────────────────────────────────

/// ITS-REST `overview/Requests_and_responses` §HTTP Methods and RFC 9110
/// §15.5.6: `DELETE /ehr` is a method the resource does not serve, so it is
/// `405` with `Allow` whatever the token grants (Veredictum case
/// `I_EHR_SERVICE.create_ehr-wrong_method`), and the served `POST /ehr` keeps
/// its scope check.
#[tokio::test]
async fn an_unserved_method_is_405_with_allow_whatever_the_grants() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = common::app(config(&uri, true)).await;
    let request = |method: &str, credential: &str| {
        common::req(method, format!("{BASE}/ehr"))
            .accept("application/json")
            .auth(credential)
            .build()
    };
    let authorized = token(&uri, "user/composition-*.cruds", &json!({}));
    let unauthorized = token(&uri, "openid", &json!({}));
    for credential in [&authorized, &unauthorized] {
        let resp = app
            .clone()
            .oneshot(request("DELETE", credential))
            .await
            .expect("response");
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
        let allow = resp
            .headers()
            .get(header::ALLOW)
            .and_then(|value| value.to_str().ok())
            .expect("RFC 9110 §15.5.6: a 405 carries Allow")
            .to_owned();
        assert!(allow.contains("POST"), "{allow}");
        assert!(!allow.contains("DELETE"), "{allow}");
    }
    let (status, body) = send_body(&app, request("POST", &unauthorized)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = send_body(&app, request("POST", &authorized)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// A request without a credential is still `401` on an unserved method: the
/// method check follows authentication and opens nothing to an anonymous
/// caller.
#[tokio::test]
async fn an_unserved_method_without_a_credential_is_401() {
    let issuer = issuer().await;
    let (_pg, app) = common::app(config(&issuer.uri(), true)).await;
    let req = common::req("DELETE", format!("{BASE}/ehr")).build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}

/// A server trusting `issuer` with the coarse role gate switched on
/// (`[authz.rbac] enabled`).
async fn rbac_app(issuer: &str) -> (testkit::TestDb, Router) {
    let (pg, service) = common::test_service().await;
    let mut cfg = config(issuer, false);
    cfg.rbac.enabled = true;
    let mut authz = ferroehr::config::authz::AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz =
        ferroehr_rest::extensions::access::authz::AuthzHandle::build(&authz, &cfg.api.base_path)
            .map(std::sync::Arc::new);
    let app = common::build_full(
        cfg,
        service,
        authz,
        ferroehr_rest::extensions::management::Observability::default(),
    )
    .await;
    (pg, app)
}

/// A token whose SMART on openEHR scopes are `system/` scopes is a backend
/// client: it is authenticated without a role and its scopes decide access
/// (owner ruling on #4467; master08 §Resource Scopes, `system` access is
/// "based on pre-configured client-specific policy"). A role-less token whose
/// scope does not cover the operation, and one holding no SMART scope, are
/// still refused.
#[tokio::test]
async fn a_system_scoped_token_without_a_role_reaches_what_its_scopes_cover() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = rbac_app(&uri).await;
    let list = format!("{BASE}/definition/template/adl1.4");
    for scope in ["system/template-*.r", "system/template-*.crud"] {
        let (status, body) =
            send_body(&app, get(&list, Some(&token(&uri, scope, &json!({}))))).await;
        assert_eq!(status, StatusCode::OK, "{scope}: {body}");
    }
    let (status, body) = send_body(
        &app,
        get(&list, Some(&token(&uri, "system/aql-*.s", &json!({})))),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an uncovering scope: {body}");
    let (status, body) =
        send_body(&app, get(&list, Some(&token(&uri, "openid", &json!({}))))).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "no SMART scope and no role: {body}"
    );
}

/// A `user/` or `patient/` token belongs to a person, so it still needs a role
/// with the role gate on (owner ruling on #4467, #2160): without one it is
/// refused `403` even when its scopes cover the operation, and a token mixing
/// a `system/` scope with a person's scope is refused alike.
#[tokio::test]
async fn a_person_scoped_token_without_a_role_is_refused() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_pg, app) = rbac_app(&uri).await;
    let list = format!("{BASE}/definition/template/adl1.4");
    for scope in [
        "user/template-*.r",
        "patient/template-*.r",
        "system/template-*.r user/template-*.r",
    ] {
        let (status, body) =
            send_body(&app, get(&list, Some(&token(&uri, scope, &json!({}))))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{scope}: {body}");
    }
    let (status, body) = send_body(
        &app,
        get(
            &list,
            Some(&token(
                &uri,
                "user/template-*.r",
                &json!({ "roles": ["USER"] }),
            )),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "a user/ token with a role: {body}");
}

/// FerroEHR starts before its authorization server answers (#6140): until
/// the issuer's metadata and key set are read, the discovery document
/// answers `503` with `Retry-After` and the reason `issuer-unread`, and so
/// does a token of the issuer; once the issuer answers, the background read
/// takes it and both are served.
#[tokio::test]
async fn an_unread_issuer_answers_503_until_it_appears() {
    let issuer = MockServer::start().await;
    let (_pg, app) = common::app(config(&issuer.uri(), true)).await;
    let response = app.clone().oneshot(get(DISCOVERY, None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        response.headers().contains_key(header::RETRY_AFTER),
        "a 503 carries Retry-After"
    );
    let (_status, body) = send_body(&app, get(DISCOVERY, None)).await;
    assert!(body.contains("issuer-unread"), "{body}");
    let bearer = token(&issuer.uri(), "user/template-*.r", &json!({}));
    let (status, _body) = send_body(
        &app,
        get(&format!("{BASE}/definition/template/adl1.4"), Some(&bearer)),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    // The same issuer now answers: its metadata and key set are mounted.
    let uri = issuer.uri();
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-authorization-server"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": uri,
            "jwks_uri": format!("{uri}/jwks"),
            "authorization_endpoint": format!("{uri}/authorize"),
            "token_endpoint": format!("{uri}/token"),
        })))
        .mount(&issuer)
        .await;
    Mock::given(method("GET"))
        .and(path("/jwks"))
        .respond_with(ResponseTemplate::new(200).set_body_string(include_str!(
            "../../../../docs/conformance/party/smart/jwks.json"
        )))
        .mount(&issuer)
        .await;
    let mut status = StatusCode::SERVICE_UNAVAILABLE;
    for _ in 0..150 {
        status = app
            .clone()
            .oneshot(get(DISCOVERY, None))
            .await
            .unwrap()
            .status();
        if status == StatusCode::OK {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(status, StatusCode::OK, "the issuer is read once it answers");
    let (_status, doc) = common::send_json(&app, get(DISCOVERY, None)).await;
    assert_eq!(doc["token_endpoint"], format!("{uri}/token"));
    let (status, body) = send_body(
        &app,
        get(&format!("{BASE}/definition/template/adl1.4"), Some(&bearer)),
    )
    .await;
    assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_ne!(status, StatusCode::UNAUTHORIZED, "{body}");
}
