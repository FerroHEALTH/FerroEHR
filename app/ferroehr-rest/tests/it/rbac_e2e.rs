// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end RBAC gate over the real axum app.
//!
//! Drives the assembled router with `tower`'s `oneshot` over the real
//! `FerroEhrService` and asserts the coarse role gate. A request the gate lets
//! through is asserted as `!= 403`, since the post-gate status is the
//! handler's, not the gate's.
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::config::rest::ApiConfig;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::config::{AuditConfig, StoreConfig, SyslogConfig};
use ferroehr::system_log::sender::{AuditSender, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;

use crate::common;
use crate::common::EXT;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use testkit::syslog_tls::SyslogTlsListener;
use tower::ServiceExt;

const BASE: &str = "/ferroehr/rest/openehr/v1";
const ISSUER: &str = "https://issuer.example";
/// The audience every fixture token is minted for: `audience` is mandatory
/// whenever `[auth]` names an issuer, so a token for another resource server
/// can never authenticate here.
const AUDIENCE: &str = "ferroehr";
const EHR_ID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";

// ── config + app assembly ─────────────────────────────────────────────────────

fn rest_config() -> AppConfig {
    let mut config = {
        let mut c = AppConfig {
            server: common::server(),
            api: ApiConfig {
                openapi_ui: ferroehr::config::management::AccessLevel::Off,
                ..Default::default()
            },
            ..Default::default()
        };
        c.api.admin = true;
        c
    };
    config.auth = common::issuer_auth(ISSUER, AUDIENCE);
    common::bind_issuer(&mut config, ISSUER);
    common::basic_users(&mut config, USERS);
    config.rbac.role_issuers = vec![common::name_of(ISSUER)];
    config
}

/// The Basic users: a clinician, an administrator and a user granted no
/// role.
const USERS: &[(&str, &[&str])] = &[("user", &["USER"]), ("root", &["ADMIN"]), ("noroles", &[])];

fn authz(enabled: bool) -> Option<Arc<AuthzHandle>> {
    let mut cfg = AuthzConfig::default();
    cfg.rbac.enabled = enabled;
    AuthzHandle::build(&cfg, &rest_config().api.base_path).map(Arc::new)
}

/// A real service over a fresh DB, optionally wired with an ATNA audit sender.
async fn service(audit: Option<AuditSender>) -> (testkit::TestDb, Arc<FerroEhrService>) {
    let (pg, pool) = common::migrated_pool().await;
    let mut svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    if let Some(sender) = audit {
        svc = svc.with_audit(sender);
    }
    common::grant_basic_users(&svc, &pool, USERS).await;
    common::bind_subjects(&pool, &[(ISSUER, "svc")]).await;
    (pg, Arc::new(svc))
}

async fn app(rbac_enabled: bool, audit: Option<AuditSender>) -> (testkit::TestDb, Router) {
    let (pg, svc) = service(audit).await;
    let app = common::build_full(
        rest_config(),
        svc,
        authz(rbac_enabled),
        ferroehr_rest::extensions::management::Observability::default(),
    )
    .await;
    (pg, app)
}

// ── ATNA capture: a TLS syslog listener + a sender pointed at it ───────────────

/// Bind a TLS syslog listener and build an [`AuditSender`] shipping DICOM records to it
/// (fail-open, login events suppressed). The returned listener receives the RFC
/// 5425 frames; each carries the DICOM `AuditMessage` XML in its `MSG` field.
async fn audit_capture() -> (testkit::TestDb, SyslogTlsListener, AuditSender) {
    let db = testkit::db().await.expect("the audit store");
    let socket = SyslogTlsListener::bind(0).await.expect("syslog listener");
    let port = socket.port;
    let cfg = AuditConfig {
        enabled: true,
        store: StoreConfig {
            verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            full_verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            max_verify_lag: ferrohealth_config::units::Duration::from_secs(0),
            ..StoreConfig::default()
        },
        syslog: Some(SyslogConfig {
            url: ferrohealth_secret::secret_url::SecretUrl::new(format!("tls://127.0.0.1:{port}")),
            tls: ferrohealth_config::tls::TlsClientSection {
                trust_roots_without_revocation_file: Some(socket.ca_file.clone()),
                ..ferrohealth_config::tls::TlsClientSection::default()
            },
            ..SyslogConfig::default()
        }),
        suppress_login_events: true,
        ..AuditConfig::default()
    };
    let (sender, _handle) = start(cfg, None, db.pool()).await.expect("audit start");
    (db, socket, sender)
}

/// How long a test waits for the audit record it asserts on. A pass returns
/// the moment the record lands, so the bound only has to cover a loaded or
/// instrumented build; no openEHR spec governs it: our own design.
const RECORD_DEADLINE: Duration = Duration::from_secs(60);

/// The first DICOM audit frame (as UTF-8) that `matches`, waiting at most
/// [`RECORD_DEADLINE`]; fails naming the frames seen when none does. A
/// silence window would read a slow record as an absent one (#3950).
async fn record_matching(socket: &mut SyslogTlsListener, matches: fn(&str) -> bool) -> String {
    let deadline = tokio::time::Instant::now() + RECORD_DEADLINE;
    let mut seen: Vec<String> = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let frame = socket.recv(left).await;
        assert!(
            frame.is_some(),
            "no matching audit record within {RECORD_DEADLINE:?}; records seen: {seen:#?}"
        );
        let xml = String::from_utf8_lossy(&frame.unwrap_or_default()).into_owned();
        if matches(&xml) {
            return xml;
        }
        seen.push(xml);
    }
}

// ── credentials + requests ────────────────────────────────────────────────────

/// A `Basic user:pw` header for a configured user.
fn basic(name: &str) -> String {
    format!("Basic {}", base64_encode(format!("{name}:pw").as_bytes()))
}

/// A bearer token carrying `scope` and no role claim.
fn bearer(scope: &str) -> String {
    let exp = u64::try_from(jiff::Timestamp::now().as_second()).unwrap() + 3600;
    common::bearer(
        &json!({ "sub": "svc", "iss": ISSUER, "aud": AUDIENCE, "exp": exp, "scope": scope }),
    )
}

/// A bearer token carrying `roles` — the RFC 9068 §2.2.3.1 carrier — and no
/// scope, which is how a role actually reaches the RBAC gate.
fn bearer_with_roles(roles: &[&str]) -> String {
    let exp = u64::try_from(jiff::Timestamp::now().as_second()).unwrap() + 3600;
    common::bearer(&json!({
        "sub": "svc",
        "iss": ISSUER,
        "aud": AUDIENCE,
        "exp": exp,
        "roles": roles,
    }))
}

fn req(method: &str, path: &str, authorization: &str) -> Request<Body> {
    common::req(method, common::full(path))
        .auth(authorization)
        .header("x-forwarded-for", "203.0.113.9")
        .json("{}")
        .build()
}

async fn status(app: &Router, request: Request<Body>) -> StatusCode {
    app.clone()
        .oneshot(request)
        .await
        .expect("oneshot")
        .status()
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn admin_op_forbidden_for_user_role() {
    let (_pg, app) = app(true, None).await;
    let s = status(
        &app,
        req("DELETE", &format!("/admin/ehr/{EHR_ID}"), &basic("user")),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "USER must not reach an admin op");
}

/// The answer to `method path` for the credential `authorization`, with `Prefer:
/// return=representation` when `preferred`, its `instance` left out: the
/// request id differs for every request.
async fn refusal(
    app: &Router,
    (method, path): (&str, &str),
    authorization: &str,
    preferred: bool,
) -> (StatusCode, Value) {
    let mut request = common::req(method, common::full(path)).auth(authorization);
    if preferred {
        request = request.prefer_representation();
    }
    let (status, mut body) = common::send_json(app, request.build()).await;
    if let Some(members) = body.as_object_mut() {
        members.remove("instance");
    }
    (status, body)
}

/// An administrative operation refused for want of the role names that role
/// and the caller's own to a request that prefers the representation, and to
/// no other; a caller without any role is told an empty list (#8124).
#[tokio::test]
async fn a_refusal_for_want_of_a_role_names_it_on_request() {
    let (_pg, app) = app(true, None).await;
    let path = format!("/admin/ehr/{EHR_ID}");
    for (user, roles) in [("user", json!(["USER"])), ("noroles", json!([]))] {
        let (status, body) = refusal(&app, ("DELETE", &path), &basic(user), true).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {body}");
        assert_eq!(body["required_role"], json!("ADMIN"), "{user}: {body}");
        assert_eq!(body["roles"], roles, "{user}: {body}");

        let (status, body) = refusal(&app, ("DELETE", &path), &basic(user), false).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {body}");
        assert_names_no_role(&body);
    }
}

/// A site that renamed the administrator's role reads its own name for it.
#[tokio::test]
async fn a_refusal_names_the_role_as_the_site_does() {
    let (_pg, svc) = service(None).await;
    let mut cfg = AuthzConfig::default();
    cfg.rbac.admin_role = "Beheerder".to_owned();
    let mut config = rest_config();
    config.rbac.admin_role = "Beheerder".to_owned();
    let authz = AuthzHandle::build(&cfg, &config.api.base_path).map(Arc::new);
    let app = common::build_full(
        config,
        svc,
        authz,
        ferroehr_rest::extensions::management::Observability::default(),
    )
    .await;
    let path = format!("/admin/ehr/{EHR_ID}");
    let (status, body) = refusal(&app, ("DELETE", &path), &basic("user"), true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["required_role"], json!("Beheerder"), "{body}");
    assert_eq!(body["roles"], json!(["USER"]), "{body}");
}

/// Holds that a refusal carries neither role member.
fn assert_names_no_role(body: &Value) {
    for member in ["required_role", "roles"] {
        assert!(body.get(member).is_none(), "{member} is told: {body}");
    }
}

/// A refusal about a patient's record or a party names no role, whatever the
/// request prefers, and one about a party is the same as for a party that
/// does not exist (#8124).
#[tokio::test]
async fn a_refusal_about_a_record_or_a_party_names_no_role() {
    let (pg, app) = app(true, None).await;
    let create = common::req("PUT", common::full(&format!("/ehr/{EHR_ID}")))
        .auth(basic("user"))
        .build();
    assert_eq!(status(&app, create).await, StatusCode::CREATED);
    let person = common::basic_person(&pg.pool(), "user").await.to_string();
    let exp = jiff::Timestamp::now().as_second() + 3600;
    // A role the clinical routes admit, and no scope the demographic ones do.
    let unscoped = common::bearer(&json!({
        "sub": "svc", "iss": ISSUER, "aud": AUDIENCE, "exp": exp,
        "roles": ["USER"], "scope": "openid",
    }));
    for preferred in [true, false] {
        let record = format!("/ehr/{EHR_ID}");
        let (status, body) = refusal(&app, ("GET", &record), &basic("noroles"), preferred).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_names_no_role(&body);

        let mut answers = Vec::new();
        for id in [person.as_str(), EHR_ID] {
            let party = format!("/demographic/person/{id}");
            let (status, body) = refusal(&app, ("GET", &party), &unscoped, preferred).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
            assert_names_no_role(&body);
            answers.push((status, body.to_string().replace(id, "the-id")));
        }
        assert_eq!(answers.first(), answers.last(), "held and unknown party");
    }
}

#[tokio::test]
async fn admin_op_passes_gate_for_admin_role() {
    let (_pg, app) = app(true, None).await;
    // ADMIN clears the RBAC gate; the concrete post-gate status is real-backend
    // behaviour — the point is the gate did NOT reject it with 403.
    let s = status(
        &app,
        req("DELETE", &format!("/admin/ehr/{EHR_ID}"), &basic("root")),
    )
    .await;
    assert_ne!(s, StatusCode::FORBIDDEN, "ADMIN must clear the gate");
}

#[tokio::test]
async fn clinical_op_allowed_for_user_role() {
    let (_pg, app) = app(true, None).await;
    let s = status(&app, req("GET", &format!("/ehr/{EHR_ID}"), &basic("user"))).await;
    assert_ne!(s, StatusCode::FORBIDDEN, "USER may reach a clinical op");
}

/// A principal with no role reaches no one else's record when RBAC is
/// enabled. Its bound `PERSON` makes it the subject of its own EHR alone
/// (#6106), so an EHR whose subject is another person refuses it.
#[tokio::test]
async fn zero_role_principal_denied_clinical() {
    let (_pg, app) = app(true, None).await;
    let create = common::req("PUT", common::full(&format!("/ehr/{EHR_ID}")))
        .auth(basic("user"))
        .build();
    let created = status(&app, create).await;
    assert_eq!(
        created,
        StatusCode::CREATED,
        "the clinician creates the EHR"
    );
    let s = status(
        &app,
        req("GET", &format!("/ehr/{EHR_ID}"), &basic("noroles")),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "a roleless principal is denied another person's EHR when RBAC is enabled"
    );
}

#[tokio::test]
async fn rbac_disabled_restores_admin_access() {
    // With RBAC disabled the handle is None → the gate is skipped; a USER reaches
    // the admin op exactly as before this feature (auth-only behaviour).
    let (_pg, app) = app(false, None).await;
    let s = status(
        &app,
        req("DELETE", &format!("/admin/ehr/{EHR_ID}"), &basic("user")),
    )
    .await;
    assert_ne!(s, StatusCode::FORBIDDEN);
}

/// A ROLE clears the admin gate; a SCOPE never does.
///
/// An OAuth2 scope grants a client delegated authority (RFC 6749 §3.3) and
/// asserts nothing about the subject's roles, so roles come only from the RFC
/// 9068 §2.2.3.1 carriers.
#[tokio::test]
async fn a_scope_never_clears_the_admin_gate_but_a_role_does() {
    let (_pg, app) = app(true, None).await;

    // A scope naming the admin role is still only a scope.
    let by_scope = status(
        &app,
        req("DELETE", &format!("/admin/ehr/{EHR_ID}"), &bearer("ADMIN")),
    )
    .await;
    assert_eq!(
        by_scope,
        StatusCode::FORBIDDEN,
        "`scope: ADMIN` must not grant the ADMIN role",
    );

    // And a token whose only "roles" were scopes has no roles at all, so it
    // fails even the clinical at-least-one-role check.
    let clinical_by_scope = status(
        &app,
        req(
            "DELETE",
            &format!("/admin/ehr/{EHR_ID}"),
            &bearer("openid profile"),
        ),
    )
    .await;
    assert_eq!(clinical_by_scope, StatusCode::FORBIDDEN);

    // The role carrier does clear it.
    let by_role = status(
        &app,
        req(
            "DELETE",
            &format!("/admin/ehr/{EHR_ID}"),
            &bearer_with_roles(&["ADMIN"]),
        ),
    )
    .await;
    assert_ne!(
        by_role,
        StatusCode::FORBIDDEN,
        "the `roles` claim must clear the admin gate",
    );
}

/// An OAuth2 principal's committer identifier names the TOKEN ISSUER as its
/// `DV_IDENTIFIER.issuer`, not this server: the subject was minted by the
/// identity provider, and `DV_IDENTIFIER.issuer` is the "authority which issues
/// the kind of id used in the id field of this object" (RM `data_types`
/// `UML/classes/org.openehr.rm.data_types.dv_identifier.adoc` §Attributes).
/// The concrete string is spec-silent — our own design/extension; what this
/// pins is that a federated subject is not attributed to the local product.
#[tokio::test]
async fn oauth2_committer_identifier_names_the_token_issuer() {
    let (_pg, app) = app(true, None).await;

    // Create an EHR as a Bearer principal, no committal headers.
    let resp = app
        .clone()
        .oneshot(
            common::req("POST", format!("{BASE}/ehr"))
                .auth(bearer_with_roles(&["USER"]))
                .build(),
        )
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::CREATED);
    let ehr_id = resp
        .headers()
        .get("ETag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_matches(['W', '/', '"'])
        .to_owned();

    // The EHR_STATUS's stored commit audit carries the issuer.
    let resp = app
        .clone()
        .oneshot(
            common::req(
                "GET",
                format!("{BASE}/ehr/{ehr_id}/versioned_ehr_status/revision_history"),
            )
            .auth(bearer_with_roles(&["USER"]))
            .accept("application/json")
            .build(),
        )
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("body");
    let history: Value = serde_json::from_slice(&bytes).expect("json");
    let identifier = &history["items"][0]["audits"][0]["committer"]["identifiers"][0];
    assert_eq!(
        identifier["type"], "oauth2",
        "identifier records the mechanism: {history}"
    );
    assert_eq!(
        identifier["issuer"], ISSUER,
        "a federated subject's issuer is the token issuer, not the product name"
    );
}

/// Sends one request as `authorization` and returns its status, its `ETag`
/// with the quotes and weak prefix removed, and its JSON body (`Null` when
/// empty).
async fn exchange(
    app: &Router,
    method: &str,
    path: &str,
    authorization: &str,
    if_match: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(format!("{BASE}{path}"))
        .header("authorization", authorization)
        .header("accept", "application/json");
    if let Some(tag) = if_match {
        builder = builder.header("if-match", format!("\"{tag}\""));
    }
    let request = match body {
        Some(json) => builder
            .header("content-type", "application/json")
            .body(Body::from(json.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("request");
    let resp = app.clone().oneshot(request).await.expect("oneshot");
    let status = resp.status();
    let etag = resp
        .headers()
        .get("ETag")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_matches(['W', '/', '"']).to_owned());
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("body");
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("json")
    };
    (status, etag, json)
}

/// With no committal headers, the committer a write records names the caller's
/// login in the authority that issued it, whether the service builds the
/// default (EHR creation) or the REST adapter does (an `EHR_STATUS` update):
/// the token issuer for a Bearer caller, `ferroehr` for a Basic one. The
/// authority is `DV_IDENTIFIER.issuer` (RM `data_types`
/// `UML/classes/org.openehr.rm.data_types.dv_identifier.adoc` §Attributes);
/// the concrete string is spec-silent, our own design.
#[tokio::test]
async fn default_committer_names_the_callers_issuer_on_both_paths() {
    let (_pg, app) = app(true, None).await;
    let callers = [
        (
            basic("user"),
            "user",
            "basic",
            ferroehr::service::DEFAULT_SYSTEM_ID,
        ),
        (bearer_with_roles(&["USER"]), "svc", "oauth2", ISSUER),
    ];
    for (authorization, subject, id_type, issuer) in callers {
        let (created, ehr_id, _) = exchange(&app, "POST", "/ehr", &authorization, None, None).await;
        assert_eq!(created, StatusCode::CREATED, "{id_type}: EHR created");
        let ehr_id = ehr_id.expect("ETag names the EHR");

        let status_path = format!("/ehr/{ehr_id}/ehr_status");
        let (read, version, ehr_status) =
            exchange(&app, "GET", &status_path, &authorization, None, None).await;
        assert_eq!(read, StatusCode::OK, "{id_type}: EHR_STATUS read");
        let version = version.expect("ETag names the EHR_STATUS version");
        let (updated, _, _) = exchange(
            &app,
            "PUT",
            &status_path,
            &authorization,
            Some(&version),
            Some(&ehr_status),
        )
        .await;
        assert_eq!(
            updated,
            StatusCode::NO_CONTENT,
            "{id_type}: EHR_STATUS updated"
        );

        let history_path = format!("/ehr/{ehr_id}/versioned_ehr_status/revision_history");
        let (listed, _, history) =
            exchange(&app, "GET", &history_path, &authorization, None, None).await;
        assert_eq!(listed, StatusCode::OK, "{id_type}: revision history");
        let audits: Vec<&Value> = history["items"]
            .as_array()
            .expect("items")
            .iter()
            .flat_map(|item| item["audits"].as_array().expect("audits"))
            .collect();
        assert_eq!(
            audits.len(),
            2,
            "{id_type}: the creation and the update: {history}"
        );
        for audit in audits {
            let identifier = &audit["committer"]["identifiers"][0];
            assert_eq!(
                audit["committer"]["external_ref"]["type"], "PERSON",
                "{id_type}: the bound PERSON commits: {history}"
            );
            assert_eq!(identifier["id"], subject, "{id_type}: {history}");
            assert_eq!(identifier["type"], id_type, "{id_type}: {history}");
            assert_eq!(identifier["issuer"], issuer, "{id_type}: {history}");
        }
    }
}

#[tokio::test]
async fn rbac_deny_is_audited() {
    // A 403 from the RBAC gate carries the Principal, so the ATNA audit layer
    // records a failure audit for the denied caller. The emitter ships a
    // DICOM record over syslog/TLS; we assert on the frame: a
    // User-Authentication event (`csd-code="110114"`, DICOM PS3.15 §A.5.1 —
    // a rejected access attempt), a minor-failure outcome
    // (`EventOutcomeIndicator="4"`), attributed to `user`.
    let (_audit, mut socket, sender) = audit_capture().await;
    let (_pg, app) = app(true, Some(sender)).await;

    let s = status(
        &app,
        req("DELETE", &format!("/admin/ehr/{EHR_ID}"), &basic("user")),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let xml = record_matching(&mut socket, |xml| xml.contains(r#"UserID="user""#)).await;
    assert!(
        xml.contains(r#"csd-code="110114""#),
        "User-Authentication event: {xml}"
    );
    assert!(
        xml.contains(r#"EventOutcomeIndicator="4""#),
        "minor-failure outcome: {xml}"
    );
    assert!(
        xml.contains(r#"UserID="user""#),
        "attributed to `user`: {xml}"
    );
}

// ── GET /admin/config — the redacted effective configuration ───────────────────

/// A GET request with no `Authorization` header (the unauthenticated probe).
fn get_unauth(path: &str) -> Request<Body> {
    common::req("GET", common::full(path)).build()
}

/// Build the app with a populated redacted config snapshot in the observability
/// bundle, so `GET /admin/config` returns a real body. The snapshot is produced
/// by the production redaction method (`FerroEhrConfig::to_redacted_json`).
async fn app_with_config_snapshot(snapshot: Value) -> (testkit::TestDb, Router) {
    let (pg, svc) = service(None).await;
    let obs = ferroehr_rest::extensions::management::Observability {
        env_snapshot: Arc::new(snapshot),
        ..Default::default()
    };
    let app = common::build_full(rest_config(), svc, authz(true), obs).await;
    (pg, app)
}

#[tokio::test]
async fn admin_config_unauthenticated_is_401() {
    let (_pg, app) = app(true, None).await;
    let s = status(&app, get_unauth("/admin/config")).await;
    assert_eq!(
        s,
        StatusCode::UNAUTHORIZED,
        "an unauthenticated caller must not read /admin/config"
    );
}

#[tokio::test]
async fn admin_config_forbidden_for_user_role() {
    let (_pg, app) = app(true, None).await;
    let s = status(&app, req("GET", "/admin/config", &basic("user"))).await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "a USER must not reach the admin config view"
    );
}

#[tokio::test]
async fn admin_config_admin_gets_redacted_snapshot() {
    // The production redaction method builds the snapshot from a config whose
    // DB DSN carries a credential; the admin caller receives the tree with the
    // credential masked (structural `SecretUrl` redaction), never the secret.
    let mut cfg = ferroehr::config::FerroEhrConfig::default();
    cfg.database.url = ferrohealth_secret::secret_url::SecretUrl::new(
        "postgres://dbuser:TOP_SECRET_PW@db.internal:5432/ferroehr",
    );
    let snapshot = cfg.to_redacted_json().expect("redacted json");

    let (_pg, app) = app_with_config_snapshot(snapshot).await;
    let resp = app
        .clone()
        .oneshot(req("GET", "/admin/config", &basic("root")))
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK, "ADMIN clears the gate");
    let bytes = http_body_util::BodyExt::collect(resp.into_body())
        .await
        .expect("body")
        .to_bytes();
    let body = String::from_utf8_lossy(&bytes);
    assert!(
        !body.contains("TOP_SECRET_PW"),
        "the DB credential must not leak: {body}"
    );
    assert!(
        body.contains("postgres://***@db.internal:5432/ferroehr"),
        "the DSN must be present with credentials masked: {body}"
    );
}

/// Userinfo written into every URL key of the configuration reaches neither
/// `GET {base}/admin/config` nor `GET /management/env`: both serve the snapshot
/// the binary builds with `FerroEhrConfig::to_redacted_json`, and each URL keeps
/// its host and path with the userinfo masked.
#[tokio::test]
async fn no_url_userinfo_reaches_admin_config_or_management_env() {
    use ferroehr::config::management::{AccessLevel, EndpointLevels, ManagementConfig};
    use ferrohealth_secret::secret_url::SecretUrl;

    let leaky = |n: u32| SecretUrl::new(format!("https://u{n}:URL_PW_SENTINEL_{n}@h{n}/p"));
    let mut cfg = ferroehr::config::FerroEhrConfig::default();
    cfg.database.url = leaky(1);
    cfg.terminology = Some(
        ferroehr::service::terminology::config::TerminologyServerConfig {
            endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
                url: leaky(2),
                credentials: ferrohealth_smart::config::credentials::CredentialsSection {
                    oauth: Some(ferrohealth_smart::config::credentials::OauthSection {
                        token_endpoint: SecretUrl::new("https://u3:URL_PW_SENTINEL_3@h3/p"),
                        ..ferrohealth_smart::config::credentials::OauthSection::default()
                    }),
                    onward: Some(ferrohealth_smart::config::onward::OnwardSection {
                        token_endpoint: leaky(12),
                        ..ferrohealth_smart::config::onward::OnwardSection::default()
                    }),
                    ..ferrohealth_smart::config::credentials::CredentialsSection::default()
                },
                ..ferrohealth_smart::config::endpoint::EndpointSection::default()
            },
            ..ferroehr::service::terminology::config::TerminologyServerConfig::default()
        },
    );
    cfg.telemetry.otlp = Some(ferrohealth_telemetry::section::OtlpSection {
        endpoint: leaky(6),
        ..ferrohealth_telemetry::section::OtlpSection::default()
    });
    cfg.record.multimedia.s3.url = Some(leaky(7));
    cfg.audit.syslog = Some(SyslogConfig {
        url: leaky(8),
        ..SyslogConfig::default()
    });
    cfg.auth.smart.platform_base_url = Some(leaky(9));
    cfg.server.public_base_url = Some(leaky(10));
    cfg.auth.shared.issuer = common::named([ferrohealth_smart::config::IssuerEntry {
        issuer: SecretUrl::new("https://idp.example"),
        introspection: Some(ferrohealth_smart::config::IntrospectionSection {
            endpoint: leaky(13),
            ..ferrohealth_smart::config::IntrospectionSection::default()
        }),
        ..ferrohealth_smart::config::IssuerEntry::default()
    }]);
    let snapshot = cfg.to_redacted_json().expect("redacted json");

    let (_pg, svc) = service(None).await;
    let obs = ferroehr_rest::extensions::management::Observability {
        management: ManagementConfig {
            enabled: true,
            endpoints: EndpointLevels {
                env: AccessLevel::AdminOnly,
                ..EndpointLevels::default()
            },
            ..ManagementConfig::default()
        },
        env_snapshot: Arc::new(snapshot),
        ..Default::default()
    };
    let app = common::build_full(rest_config(), svc, authz(true), obs).await;
    for uri in [format!("{EXT}/admin/config"), "/management/env".to_owned()] {
        let request = common::req("GET", &uri).auth(basic("root")).build();
        let resp = app.clone().oneshot(request).await.expect("oneshot");
        assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        let bytes = http_body_util::BodyExt::collect(resp.into_body())
            .await
            .expect("body")
            .to_bytes();
        let body = String::from_utf8_lossy(&bytes);
        assert!(
            !body.contains("URL_PW_SENTINEL"),
            "URL userinfo leaked from {uri}: {body}"
        );
        // URL 11 was `[auth.scim] public_base_url`, which URL 10 replaces.
        for n in (1..=13).filter(|n| ![4, 5, 11].contains(n)) {
            assert!(
                body.contains(&format!("https://***@h{n}/p")),
                "URL {n} lost its host and path in {uri}: {body}"
            );
        }
    }
}

// ── base64 helper ─────────────────────────────────────────────────────────────

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
