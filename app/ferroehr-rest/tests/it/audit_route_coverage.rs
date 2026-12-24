// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every route of the assembled router writes exactly one access record.
//!
//! The route set is enumerated from the router itself
//! (`extensions_document`, built from the same `utoipa-axum` composition that
//! mounts the routes), each route is driven once by an admin principal of its
//! own, and the local Audit Record Repository must then hold exactly one record
//! of the route's operation id naming that principal (for the two `DIVERGENT`
//! routes, of the released id the record keeps). A route added without
//! the audit layer fails here, which is the hazard the logging
//! component's hazard log lists first: an access that is not recorded.
//! Regulation (EU) 2025/327 Annex II 3.2 asks the logging component to record
//! "every access event" (`docs/law/eu/ehds/text.html Annex II 3.2`). No openEHR
//! spec governs access logging, so the coverage property is our own design.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::config::management::AccessLevel;
use ferroehr::config::rest::ApiConfig;
use ferroehr::config::smart::SmartConfig;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::sender::start;
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use ferroehr_rest::system_log::classify::audit_for;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::common;

const ISSUER: &str = "https://issuer.example";
const AUDIENCE: &str = "ferroehr";

/// The one value substituted for every `{param}` capture: a record is written
/// whatever the outcome, so a probe value only has to route.
const PROBE_PARAM: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";

/// The routes that write no access record by design, each with its reason.
const EXEMPT: &[(&str, &str, &str)] = &[
    (
        "GET",
        "/health",
        "orchestrator probe outside the API router: no credential, no patient data",
    ),
    (
        "GET",
        "/health/liveness",
        "orchestrator probe outside the API router: no credential, no patient data",
    ),
    (
        "GET",
        "/health/readiness",
        "orchestrator probe outside the API router: no credential, no patient data",
    ),
    (
        "GET",
        "/ferroehr/rest/status",
        "public status document: versions and profile only, no patient data",
    ),
    (
        "GET",
        "/ferroehr/rest/.well-known/smart-configuration",
        "SMART discovery document: server metadata, read before any token exists",
    ),
    (
        "GET",
        "/ferroehr/rest/api-docs/openapi.json",
        "the served OpenAPI document: API description, no patient data",
    ),
    (
        "GET",
        "/ferroehr/rest/api-docs/ferroehr-{family}.openapi.json",
        "the served OpenAPI document: API description, no patient data",
    ),
    (
        "GET",
        "/ferroehr/rest/swagger-ui",
        "static Swagger UI assets, no patient data",
    ),
    (
        "OPTIONS",
        "/ferroehr/rest/openehr/v1",
        "the System OPTIONS manifest: capability metadata, no patient data",
    ),
    (
        "GET",
        "/management/info",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/env",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/prometheus",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/metrics",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/metrics/{name}",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/loggers",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "POST",
        "/management/loggers",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "DELETE",
        "/management/loggers",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/flamegraph",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/health",
        "management surface: node state under management_* operation ids, no patient data",
    ),
    (
        "GET",
        "/management/status",
        "management surface: node state under management_* operation ids, no patient data",
    ),
];

/// The routes whose access record carries another operation id than the served
/// document declares, each with the record's id and the reason.
///
/// The released ITS-REST OAS gives the EHR and the demographic CONTRIBUTION
/// operations the same ids in two separate documents
/// (`specifications/operations/demographic_contribution_create.yaml` and
/// `contribution_create.yaml` both declare `contribution_create`). One served
/// document needs unique ids (OpenAPI 3.1.0 §4.8.10.1), so the demographic pair
/// is served under its released file name while the record keeps the released
/// id.
///
/// The audit search is one operation on two routes, `GET` and the `POST` that
/// FHIR R4 `http.html#search` asks for, so both records name it alike.
const DIVERGENT: &[(&str, &str, &str, &str)] = &[
    (
        "POST",
        "/ferroehr/rest/openehr/v1/demographic/contribution",
        "contribution_create",
        "served as demographic_contribution_create: the released id is shared with the EHR API",
    ),
    (
        "GET",
        "/ferroehr/rest/openehr/v1/demographic/contribution/{contribution_uid}",
        "contribution_get",
        "served as demographic_contribution_get: the released id is shared with the EHR API",
    ),
    (
        "POST",
        "/ferroehr/rest/fhir/r4/AuditEvent/_search",
        "audit_event_search",
        "served as audit_event_search_form: the same search as the GET, its parameters in the body",
    ),
];

/// Every `(method, path)` the assembled router mounts, with the operation id
/// the served document declares for it.
fn mounted(cfg: &AppConfig) -> BTreeMap<(String, String), Option<String>> {
    let doc = ferroehr_rest::extensions::openapi::extensions_document(cfg);
    let mut out = BTreeMap::new();
    for (path, item) in &doc.paths.paths {
        for (method, operation) in [
            ("GET", &item.get),
            ("PUT", &item.put),
            ("POST", &item.post),
            ("DELETE", &item.delete),
            ("PATCH", &item.patch),
            ("HEAD", &item.head),
            ("OPTIONS", &item.options),
            ("TRACE", &item.trace),
        ] {
            if let Some(operation) = operation {
                out.insert(
                    (method.to_owned(), path.clone()),
                    operation.operation_id.clone(),
                );
            }
        }
    }
    out
}

/// Authentication on with a bearer token (cheap per request), the admin group
/// mounted, and every optional surface the exempt table names switched on so
/// the table is checked against what is served.
fn config() -> AppConfig {
    {
        let mut c = AppConfig {
            server: common::server(),
            api: ApiConfig {
                openapi_ui: AccessLevel::Public,
                ..Default::default()
            },
            auth: common::issuer_auth(ISSUER, AUDIENCE),
            rbac: common::rbac_trusting(ISSUER),
            ..Default::default()
        };
        c.api.admin = true;
        c.auth.smart = SmartConfig {
            discovery: true,
            ..SmartConfig::default()
        };
        c
    }
}

/// An audited app over a fresh database with the local store on.
async fn app() -> (testkit::TestDb, PgPool, Router) {
    let (db, pool) = common::migrated_pool().await;
    let audit = common::local_audit();
    let (sender, _handle) = start(audit, None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_audit(sender)
        .with_audit_store(AuditStore::new(pool.clone()));
    let authz = AuthzHandle::build(&AuthzConfig::default(), &config().api.base_path).map(Arc::new);
    let issuer = common::metadata_issuer().await;
    let served = AppConfig {
        server: common::server(),
        auth: common::trusting(vec![common::entry(issuer, AUDIENCE)]),
        rbac: common::rbac_trusting(issuer),
        ..config()
    };
    let app = common::build_full(served, Arc::new(svc), authz, Observability::default()).await;
    (db, pool, app)
}

/// An admin bearer token for `subject`, holding every scope the route table
/// names (the outbox feed's own included), so no role or scope gate stops a
/// route before its handler and the record names the probe that caused it.
fn admin_bearer(subject: &str) -> String {
    let exp = u64::try_from(jiff::Timestamp::now().as_second()).expect("timestamp") + 3600;
    let claims: Value = json!({
        "sub": subject,
        "iss": common::started_metadata_issuer(),
        "aud": AUDIENCE,
        "exp": exp,
        "roles": ["ADMIN"],
        "scope": format!(
            "{} __ferroehr.outbox __ferroehr.ehr_existence",
            common::FULL_SCOPES
        ),
    });
    common::bearer(&claims)
}

/// Substitute every `{param}` capture with [`PROBE_PARAM`].
fn concrete(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c == '{' {
            for skipped in chars.by_ref() {
                if skipped == '}' {
                    break;
                }
            }
            out.push_str(PROBE_PARAM);
        } else {
            out.push(c);
        }
    }
    out
}

/// Drive one route as `subject`.
async fn drive(app: &Router, subject: &str, method: &str, path: &str) {
    let request = common::req(method, concrete(path))
        .auth(admin_bearer(subject))
        .json("{}")
        .build();
    app.clone().oneshot(request).await.expect("oneshot");
}

/// The stored records of `subjects`, as operation ids keyed by principal.
async fn records(pool: &PgPool, subjects: &[String]) -> BTreeMap<String, Vec<Option<String>>> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT principal, operation FROM audit.access_trail WHERE principal = ANY($1)",
    )
    .bind(subjects)
    .fetch_all(pool)
    .await
    .expect("read the trail");
    let mut out: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
    for (subject, operation) in rows {
        out.entry(subject).or_default().push(operation);
    }
    out
}

/// The records of `subjects` once the drain has settled: every probe has a
/// record, or no new record has landed for two seconds.
async fn settled(pool: &PgPool, subjects: &[String]) -> BTreeMap<String, Vec<Option<String>>> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut seen = 0;
    let mut quiet_since = Instant::now();
    loop {
        let stored = records(pool, subjects).await;
        let count: usize = stored.values().map(Vec::len).sum();
        if count != seen {
            seen = count;
            quiet_since = Instant::now();
        }
        if stored.len() == subjects.len()
            || quiet_since.elapsed() > Duration::from_secs(2)
            || Instant::now() > deadline
        {
            return stored;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Whether the exempt table names `method` `path`.
fn exempt(method: &str, path: &str) -> bool {
    EXEMPT.iter().any(|(m, p, _)| *m == method && *p == path)
}

/// The operation id the access record of `method` `path` carries: the one the
/// served document declares, or the released id of a divergent route.
fn recorded_operation(method: &str, path: &str, served: Option<&str>) -> String {
    let served = served.unwrap_or_else(|| panic!("{method} {path} declares no operation id"));
    DIVERGENT
        .iter()
        .find(|(m, p, _, _)| *m == method && *p == path)
        .map_or(served, |(_, _, recorded, _)| recorded)
        .to_owned()
}

/// Every mounted route outside the exempt table carries an operation the
/// operation table classifies, so its access record names its own action,
/// resource class and domain; no fallback class exists (#5602).
#[test]
fn every_audited_route_has_an_audit_classification() {
    let mut unclassified = Vec::new();
    for ((method, path), operation_id) in &mounted(&config()) {
        if exempt(method, path) {
            continue;
        }
        let recorded = recorded_operation(method, path, operation_id.as_deref());
        if audit_for(&recorded).is_none() {
            unclassified.push(format!("{method} {path} ({recorded})"));
        }
    }
    assert!(
        unclassified.is_empty(),
        "mounted routes whose operation has no audit classification \
         (add a row to app/ferroehr-rest/src/api/operation.rs): {unclassified:#?}"
    );
}

/// The exempt and divergent tables name only mounted routes, and every other
/// mounted route writes exactly one access record carrying its operation id,
/// or the released id a divergent route's record keeps.
#[tokio::test]
async fn every_route_writes_exactly_one_access_record() {
    let cfg = config();
    let mounted = mounted(&cfg);
    let stale: Vec<String> = EXEMPT
        .iter()
        .filter(|(m, p, _)| !mounted.contains_key(&((*m).to_owned(), (*p).to_owned())))
        .map(|(m, p, _)| format!("{m} {p}"))
        .collect();
    assert!(
        stale.is_empty(),
        "exempt routes the router no longer mounts: {stale:#?}"
    );
    let stale_divergent: Vec<String> = DIVERGENT
        .iter()
        .filter(|(m, p, _, _)| !mounted.contains_key(&((*m).to_owned(), (*p).to_owned())))
        .map(|(m, p, _, _)| format!("{m} {p}"))
        .collect();
    assert!(
        stale_divergent.is_empty(),
        "divergent routes the router no longer mounts: {stale_divergent:#?}"
    );

    let (_db, pool, app) = app().await;
    let mut probes = Vec::new();
    for ((method, path), operation_id) in &mounted {
        if exempt(method, path) {
            continue;
        }
        let expected = recorded_operation(method, path, operation_id.as_deref());
        let subject = format!("route-probe-{}", probes.len());
        drive(&app, &subject, method, path).await;
        probes.push((format!("{method} {path}"), expected, subject));
    }
    assert!(!probes.is_empty(), "the router mounts audited routes");

    let subjects: Vec<String> = probes.iter().map(|(_, _, s)| s.clone()).collect();
    let stored = settled(&pool, &subjects).await;
    let mut defects = Vec::new();
    for (route, expected, subject) in &probes {
        let operations = stored.get(subject).cloned().unwrap_or_default();
        let matching = operations
            .iter()
            .filter(|op| op.as_deref() == Some(expected.as_str()))
            .count();
        if matching != 1 {
            defects.push(format!(
                "{route}: expected one `{expected}` record, found {operations:?}"
            ));
        }
    }
    assert!(
        defects.is_empty(),
        "routes without exactly one access record: {defects:#?}"
    );
}

/// The access record carries the server's request id, the one a client that
/// sent none receives in `x-request-id`, so a record can be matched to the
/// response that caused it and to its request-log line.
#[tokio::test]
async fn the_access_record_carries_the_request_id_the_client_received() {
    let (_db, pool, app) = app().await;
    let subject = "request-id-probe";
    let request = common::req("GET", concrete(&format!("{}/ehr/{{ehr_id}}", common::BASE)))
        .auth(admin_bearer(subject))
        .build();
    let response = app.oneshot(request).await.expect("oneshot");
    let sent = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .expect("the response carries x-request-id");

    let deadline = Instant::now() + Duration::from_secs(30);
    let stored: Option<String> = loop {
        let row: Option<(Option<String>,)> =
            sqlx::query_as("SELECT request_id FROM audit.access_trail WHERE principal = $1")
                .bind(subject)
                .fetch_optional(&pool)
                .await
                .expect("read the trail");
        if let Some((request_id,)) = row {
            break request_id;
        }
        assert!(Instant::now() < deadline, "no access record landed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(stored.as_deref(), Some(sent.as_str()));
}
