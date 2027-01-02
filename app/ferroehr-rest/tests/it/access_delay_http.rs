// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHDS Art. 3(3) delay of the person's own access, end to end over the
//! assembled router (#4351).
//!
//! Regulation (EU) 2025/327 Art. 3(1) gives a person access to their data
//! "immediately after" it is registered, and Art. 3(3) lets a Member State
//! delay that access "for a limited period of time until a health
//! professional is able to properly communicate and explain" it
//! (`docs/law/eu/ehds/text.html`). The tests assert that a composition of a
//! configured category reads as absent to a patient-context request (a SMART
//! `patient/` grant) until a professional releases it or its limit passes,
//! that a professional always reads it, that the release and the expiry are
//! access records, and that a deployment without the delay withholds nothing.
//! No openEHR spec governs a delay of the person's access: our own
//! design/extension.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;
use crate::common::{BASE, EXT};

const ISSUER: &str = "https://issuer.example";
/// The issuer of the person's own tokens, an issuer of its own.
pub(crate) const PATIENTS: &str = "https://patients.example";
const AUDIENCE: &str = "ferroehr";
/// The professional's subject.
const PROFESSIONAL: &str = "dr-jansen";
/// The person's portal login.
pub(crate) const PATIENT: &str = "patient-7";

/// A deployment with the delay on for patient summaries (72 hours) when
/// `delayed`, the professional's and the patient's issuer bound, auditing to
/// the local store, and the IPS template uploaded.
pub(crate) async fn app(delayed: bool) -> (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router) {
    app_with(delayed, &[]).await
}

/// [`app`], with the logins `bound` of the professionals' issuer each bound
/// to a `PERSON` and RBAC on, the roles of that issuer's tokens trusted, when
/// any is named.
async fn app_with(
    delayed: bool,
    bound: &[&str],
) -> (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router) {
    let (db, pool) = common::migrated_pool().await;
    let svc = audited_service(&pool, delayed).await;
    let mut config = common::api_config(true);
    config.auth = common::persons_and_patients(ISSUER, PATIENTS, AUDIENCE);
    common::bind_subjects(&pool, &[(ISSUER, PROFESSIONAL)]).await;
    let mut authz = None;
    let mut uploader = professional();
    if !bound.is_empty() {
        common::bind_issuer(&mut config, ISSUER);
        config.rbac.role_issuers = vec![common::name_of(ISSUER)];
        let logins: Vec<_> = bound.iter().map(|sub| (ISSUER, *sub)).collect();
        common::bind_subjects(&pool, &logins).await;
        let mut rbac = AuthzConfig::default();
        rbac.rbac.enabled = true;
        authz = AuthzHandle::build(&rbac, &config.api.base_path).map(Arc::new);
        uploader = staff(PROFESSIONAL, &["ADMIN", "USER"]);
    }
    let app = common::build_full(config, Arc::clone(&svc), authz, Observability::default()).await;
    let (status, body) = send(
        &app,
        "POST",
        &format!("{BASE}/definition/template/adl1.4"),
        &uploader,
        Some(("application/xml", common::ips_opt_xml())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (db, pool, svc, app)
}

/// A service over `pool` auditing to the local store, with the category map
/// mirrored and, when `delayed`, the delay on for patient summaries (72 hours).
pub(crate) async fn audited_service(pool: &PgPool, delayed: bool) -> Arc<FerroEhrService> {
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
            .with_audit(sender)
            .with_audit_store(AuditStore::new(pool.clone())),
    );
    if delayed {
        svc.put_policy_register(
            Register::AccessDelay,
            0,
            r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
        )
        .await
        .expect("turn the access delay on");
    }
    svc.mirror_category_map()
        .await
        .expect("mirror the category map");
    svc
}

/// The professional's token: every `user/` grant and the product scope.
pub(crate) fn professional() -> String {
    common::bearer(
        &json!({ "sub": PROFESSIONAL, "iss": ISSUER, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600 }),
    )
}

/// A token of the professionals' issuer for `sub`, holding `roles`.
fn staff(sub: &str, roles: &[&str]) -> String {
    common::bearer(&json!({ "sub": sub, "iss": ISSUER, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600, "roles": roles }))
}

/// The person's token: `patient/` read and query grants in the launch context
/// of `ehr`.
pub(crate) fn patient(ehr: &str) -> String {
    patient_with(ehr, "patient/composition-*.r patient/aql-*.s")
}

/// The person's token for `scope` in the launch context of `ehr`.
pub(crate) fn patient_with(ehr: &str, scope: &str) -> String {
    common::bearer(&json!({ "sub": PATIENT, "iss": PATIENTS, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600,
        "scope": scope, "ehrId": ehr }))
}

/// Sends `method uri` with `credential` and an optional body.
pub(crate) async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    credential: &str,
    body: Option<(&str, String)>,
) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, credential)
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

/// Creates the person's EHR, whose subject is the `PERSON` their portal
/// login is a key of, and commits the IPS composition into it as the
/// professional; returns the EHR id and the composition's object id.
pub(crate) async fn record(app: &Router, pool: &PgPool) -> (String, String) {
    let person = common::patient_person(pool, PATIENTS, PATIENT).await;
    let ehr = ehr_as(app, &professional(), Some(&common::person_status(person))).await;
    let vo = commit(app, &ehr).await;
    (ehr, vo)
}

/// Creates an EHR as `credential`, with the `EHR_STATUS` `status` when one is
/// given; returns its id.
pub(crate) async fn ehr_as(app: &Router, credential: &str, status: Option<&Value>) -> String {
    let body = status.map(|status| ("application/json", status.to_string()));
    let (code, body) = send(app, "POST", &format!("{BASE}/ehr"), credential, body).await;
    assert_eq!(code, StatusCode::CREATED, "EHR create: {body}");
    serde_json::from_str::<Value>(&body).expect("EHR json")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned()
}

/// Creates, as `credential`, the EHR whose subject is the `PERSON` the login
/// `sub` of the professionals' issuer is bound to; returns its id.
async fn own_ehr(app: &Router, pool: &PgPool, sub: &str, credential: &str) -> String {
    let person = common::bound_person(pool, &common::logins_of(ISSUER), sub)
        .await
        .expect("the login's PERSON is committed");
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": { "_type": "PARTY_SELF", "external_ref": {
            "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() } } },
        "is_queryable": true,
        "is_modifiable": true
    });
    ehr_as(app, credential, Some(&status)).await
}

/// Commits the IPS composition into `ehr` as the professional; returns its
/// object id.
pub(crate) async fn commit(app: &Router, ehr: &str) -> String {
    commit_as(app, ehr, &professional()).await
}

/// Commits the IPS composition into `ehr` as `credential`, a token of
/// [`PROFESSIONAL`], composed by the placeholder naming them (#6130); returns
/// its object id.
async fn commit_as(app: &Router, ehr: &str, credential: &str) -> String {
    let mut composition = common::ips_canonical_composition();
    composition["composer"] = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": ISSUER, "id": PROFESSIONAL }] });
    let (status, headers, body) = common::send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::AUTHORIZATION, credential)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(composition.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {body}");
    headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .split("::")
        .next()
        .expect("object id")
        .to_owned()
}

/// The status of a read of the composition `vo` with `credential`.
pub(crate) async fn read(app: &Router, ehr: &str, vo: &str, credential: &str) -> StatusCode {
    send(
        app,
        "GET",
        &format!("{BASE}/ehr/{ehr}/composition/{vo}"),
        credential,
        None,
    )
    .await
    .0
}

/// The composition uids a query scoped to `ehr` returns to `credential`.
pub(crate) async fn composition_uids(app: &Router, ehr: &str, credential: &str) -> Vec<String> {
    uids_of(app, &format!("&ehr_id={ehr}"), credential).await
}

/// The composition uids a query across the population returns to
/// `credential`.
async fn population_uids(app: &Router, credential: &str) -> Vec<String> {
    uids_of(app, "", credential).await
}

/// The composition uids the query with the parameters `scope` returns to
/// `credential`.
async fn uids_of(app: &Router, scope: &str, credential: &str) -> Vec<String> {
    let q = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    let (status, body) = send(
        app,
        "GET",
        &format!("{BASE}/query/aql?q={q}{scope}"),
        credential,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "query: {body}");
    serde_json::from_str::<Value>(&body).expect("RESULT_SET JSON")["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The professional posts `body` to the admin route `path`.
pub(crate) async fn admin(app: &Router, path: &str, body: &Value) -> (StatusCode, String) {
    send(
        app,
        "POST",
        &format!("{EXT}/admin/{path}"),
        &professional(),
        Some(("application/json", body.to_string())),
    )
    .await
}

/// The principal of the access record whose object is `resource`, once the
/// trail holds it.
async fn recorded(pool: &PgPool, resource: &str) -> Option<String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let row: Option<(Option<String>,)> = sqlx::query_as(
            "SELECT principal FROM audit.access_trail WHERE resource_id = $1 \
             ORDER BY chain_seq DESC LIMIT 1",
        )
        .bind(resource)
        .fetch_optional(pool)
        .await
        .expect("read the trail");
        if let Some((principal,)) = row {
            return principal;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no access record of {resource}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A composition of a delayed category reads as absent to the person, by id,
/// in a query and in the version history, until a professional releases it;
/// the professional reads it throughout, and the release is an access record
/// naming the professional.
#[tokio::test]
async fn a_new_result_is_withheld_from_the_person_until_a_professional_releases_it() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);

    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
    let (status, body) = send(
        &app,
        "GET",
        &format!("{BASE}/ehr/{ehr}/versioned_composition/{vo}/revision_history"),
        &person,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let uids = composition_uids(&app, &ehr, &person).await;
    assert!(!uids.iter().any(|uid| uid.starts_with(&vo)), "{uids:?}");

    assert_eq!(read(&app, &ehr, &vo, &professional()).await, StatusCode::OK);
    let uids = composition_uids(&app, &ehr, &professional()).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&vo)), "{uids:?}");

    let (status, body) = admin(
        &app,
        "access-delay/release",
        &json!({ "ehr_id": ehr, "vo_id": vo }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
    let uids = composition_uids(&app, &ehr, &person).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&vo)), "{uids:?}");
    assert_eq!(
        recorded(&pool, &format!("access-delay:{vo}"))
            .await
            .as_deref(),
        Some(PROFESSIONAL),
        "the release names the professional who made it"
    );
}

/// Regulation (EU) 2025/327 Art. 3(1) and 3(3), GDPR Art. 18(3): what ends a delay or a
/// restriction takes nothing from the person, so it waits for no journal of withdrawals
/// ([recovery], our own design, #8361). What begins one does, and says it is not in force.
#[tokio::test]
async fn a_hold_and_a_restriction_end_while_the_journal_cannot_be_written() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    let document = json!({ "ehr_id": ehr, "vo_id": vo });
    let hold = json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss" });
    let restriction = json!({ "ehr_id": ehr, "ground": "gdpr-18-1-a" });
    let (status, answer) = admin(&app, "restriction", &restriction).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = true, refusing = true")
        .execute(&pool)
        .await
        .expect("the store notes it");

    for (path, body) in [
        ("access-delay/release", &document),
        ("restriction/lift", &json!({ "ehr_id": ehr })),
    ] {
        let (status, answer) = admin(&app, path, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{path}: {answer}");
    }
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
    let noted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.withdrawal_note WHERE object_id = $1::uuid",
    )
    .bind(&ehr)
    .fetch_one(&pool)
    .await
    .expect("a count");
    assert_eq!(noted, 2, "the line of each follows");

    for (path, body) in [("access-delay", &hold), ("restriction", &restriction)] {
        let (status, answer) = admin(&app, path, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {answer}");
        assert!(answer.contains("NOT in force"), "{path}: {answer}");
    }
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
}

/// A hold ends by itself at its limit (Art. 3(3): "for a limited period of
/// time"): the person then reads the composition, and the expiry is recorded
/// once.
#[tokio::test]
async fn a_hold_ends_at_its_limit_and_the_expiry_is_recorded() {
    let (_db, pool, svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);

    // The limit passing, without waiting 72 hours for it.
    sqlx::query(
        "UPDATE clinical.access_delay SET withheld_at = now() - interval '73 hours', \
         withheld_until = now() - interval '1 hour' WHERE vo_id = $1::uuid",
    )
    .bind(&vo)
    .execute(&pool)
    .await
    .expect("age the hold");
    sqlx::query(
        "UPDATE clinical.vo_head SET person_withheld_until = now() - interval '1 hour' \
         WHERE vo_id = $1::uuid",
    )
    .bind(&vo)
    .execute(&pool)
    .await
    .expect("age the mark");

    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
    assert_eq!(svc.record_access_delay_expiries().await.expect("record"), 1);
    assert_eq!(svc.record_access_delay_expiries().await.expect("record"), 0);
    recorded(&pool, &format!("access-delay-expiry:{vo}")).await;
}

/// A professional holds a composition by hand within the configured limit,
/// and an end past the limit is refused.
#[tokio::test]
async fn a_professional_holds_a_composition_within_the_limit() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    let (status, body) = admin(
        &app,
        "access-delay/release",
        &json!({ "ehr_id": ehr, "vo_id": vo }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);

    let too_late = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(100);
    let (status, body) = admin(
        &app,
        "access-delay",
        &json!({ "ehr_id": ehr, "vo_id": vo, "until": too_late.to_string() }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "past the limit: {body}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);

    let (status, body) = admin(
        &app,
        "access-delay",
        &json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss at the visit" }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "hold: {body}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
    assert_eq!(read(&app, &ehr, &vo, &professional()).await, StatusCode::OK);

    let (status, body) = send(
        &app,
        "GET",
        &format!("{EXT}/admin/access-delay?ehr_id={ehr}"),
        &professional(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let register: Value = serde_json::from_str(&body).expect("register json");
    let bases: Vec<&str> = register["access_delays"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["basis"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(bases, ["professional", "category"], "newest hold first");
}

/// Moves the latest version of `vo` and its holds `hours` into the past.
async fn aged(pool: &PgPool, vo: &str, hours: i32) {
    for statement in [
        "UPDATE clinical.version SET committed_at = committed_at - make_interval(hours => $2) \
         WHERE vo_id = $1::uuid",
        "UPDATE clinical.access_delay SET withheld_at = withheld_at - make_interval(hours => $2), \
         withheld_until = withheld_until - make_interval(hours => $2) WHERE vo_id = $1::uuid",
        "UPDATE clinical.vo_head SET person_withheld_until = \
         person_withheld_until - make_interval(hours => $2) WHERE vo_id = $1::uuid",
    ] {
        sqlx::query(statement)
            .bind(vo)
            .bind(hours)
            .execute(pool)
            .await
            .expect("age the composition");
    }
}

/// When the last hold of `vo` ends.
async fn last_end(pool: &PgPool, vo: &str) -> jiff::Timestamp {
    let end: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "SELECT max(withheld_until) FROM clinical.access_delay WHERE vo_id = $1::uuid",
    )
    .bind(vo)
    .fetch_one(pool)
    .await
    .expect("the holds");
    end.to_jiff()
}

/// However often a composition is held, it is held no longer than the register's limit
/// after the first hold of its version, and the person then reads it.
#[tokio::test]
async fn a_repeated_hold_ends_with_the_first() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    aged(&pool, &vo, 40).await;
    let first = last_end(&pool, &vo).await;

    let past = first + jiff::SignedDuration::from_hours(1);
    let hold = json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss" });
    let mut later = hold.clone();
    later["until"] = json!(past.to_string());
    let (status, answer) = admin(&app, "access-delay", &later).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "past the first: {answer}");
    let release = json!({ "ehr_id": ehr, "vo_id": vo });
    for released in [false, true] {
        if released {
            let (status, answer) = admin(&app, "access-delay/release", &release).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
        }
        let (status, answer) = admin(&app, "access-delay", &hold).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
        let later = last_end(&pool, &vo).await.duration_since(first);
        assert!(
            later < jiff::SignedDuration::from_secs(1),
            "released between: {released}, {later:?} later"
        );
        assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
    }

    aged(&pool, &vo, 40).await;
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
    let (status, answer) = admin(&app, "access-delay", &hold).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "it passed: {answer}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
}

/// Commits an amendment of the first version of `vo` as the professional.
pub(crate) async fn amend(app: &Router, pool: &PgPool, ehr: &str, vo: &str) {
    let latest: String = sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::1' FROM clinical.version \
         WHERE vo_id = $1::uuid",
    )
    .bind(vo)
    .fetch_one(pool)
    .await
    .expect("the latest version");
    let mut body = common::ips_canonical_composition();
    body.as_object_mut().expect("a composition").remove("uid");
    body["composer"] = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": ISSUER, "id": PROFESSIONAL }] });
    let request = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{vo}"))
        .auth(&professional())
        .if_match(format!("\"{latest}\""))
        .json(body.to_string())
        .build();
    let (status, answer) = common::send_body(app, request).await;
    assert!(status.is_success(), "{status}: {answer}");
}

/// An amendment is new data to explain, so a professional may hold it for a period of
/// its own once the first version's has passed.
#[tokio::test]
async fn an_amendment_has_a_period_of_its_own() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    aged(&pool, &vo, 80).await;
    amend(&app, &pool, &ehr, &vo).await;
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);

    let hold = json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss" });
    let (status, answer) = admin(&app, "access-delay", &hold).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
}

/// An amendment committed while its composition is held may be held for the register's
/// limit from its own commit, and no longer.
#[tokio::test]
async fn an_amendment_during_a_hold_is_held_from_its_own_commit() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    aged(&pool, &vo, 40).await;
    let first = last_end(&pool, &vo).await;
    amend(&app, &pool, &ehr, &vo).await;
    assert_eq!(last_end(&pool, &vo).await, first, "it moves no hold");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);

    let committed: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT max(committed_at) FROM clinical.version WHERE vo_id = $1::uuid")
            .bind(&vo)
            .fetch_one(&pool)
            .await
            .expect("the amendment");
    let limit = committed.to_jiff() + jiff::SignedDuration::from_hours(72);
    let mut hold = json!({ "ehr_id": ehr, "vo_id": vo, "note": "to discuss" });
    hold["until"] = json!((limit + jiff::SignedDuration::from_mins(1)).to_string());
    let (status, answer) = admin(&app, "access-delay", &hold).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "past the limit: {answer}");
    for _ in 0..2 {
        hold["until"] = Value::Null;
        let (status, answer) = admin(&app, "access-delay", &hold).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
        assert_eq!(last_end(&pool, &vo).await, limit);
    }
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
}

/// A hold that states no reason is refused, and nothing is held.
#[tokio::test]
async fn a_hold_states_its_reason() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let ids = json!({ "ehr_id": ehr, "vo_id": vo });
    let (status, answer) = admin(&app, "access-delay/release", &ids).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    for reason in [Value::Null, json!(""), json!("  ")] {
        let mut body = ids.clone();
        body["note"] = reason;
        let (status, answer) = admin(&app, "access-delay", &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
    }
    assert_eq!(read(&app, &ehr, &vo, &patient(&ehr)).await, StatusCode::OK);
}

/// The treating professional releases a held composition from a clinical
/// route on the EHR (the owner's ruling of 2026-10-31), and the person's token
/// neither reads it while held nor releases it, whether it carries `patient/`
/// grants alone or a `user/` grant beside them.
#[tokio::test]
async fn the_treating_professional_releases_from_a_clinical_route() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let mixed = common::bearer(&json!({ "sub": PATIENT, "iss": PATIENTS, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600,
        "scope": "patient/composition-*.r user/composition-*.cruds", "ehrId": ehr }));
    let person = common::bearer(&json!({ "sub": PATIENT, "iss": PATIENTS, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600,
        "scope": "patient/composition-*.ru", "ehrId": ehr }));
    let release = format!("{EXT}/ehr/{ehr}/versioned_composition/{vo}/access-delay/release");

    assert_eq!(read(&app, &ehr, &vo, &mixed).await, StatusCode::NOT_FOUND);
    let (status, body) = send(&app, "POST", &release, &person, None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "held reads as absent: {body}"
    );
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);

    let (status, body) = send(&app, "POST", &release, &professional(), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
    assert_eq!(read(&app, &ehr, &vo, &mixed).await, StatusCode::OK);

    let (status, body) = send(&app, "POST", &release, &person, None).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the person never releases: {body}"
    );
    let (status, body) = send(&app, "POST", &release, &mixed, None).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "nor does a mixed token: {body}"
    );
}

/// The delay follows the party binding (#6108). On an EHR whose subject is the
/// `PERSON` the caller is bound to, a held composition reads as absent to the
/// caller, whether it holds a role or none, by id and in a query, until a
/// professional releases it. On anyone else's EHR the caller reads as before.
#[tokio::test]
async fn the_delay_holds_on_the_callers_own_record_by_the_party_binding() {
    let (_db, pool, _svc, app) = app_with(true, &[PROFESSIONAL, "gina"]).await;
    let jansen = staff(PROFESSIONAL, &["USER"]);
    let gina = staff("gina", &["USER"]);
    let gina_alone = staff("gina", &[]);
    let own = own_ehr(&app, &pool, "gina", &jansen).await;
    let held = commit_as(&app, &own, &jansen).await;
    let other = ehr_as(&app, &jansen, None).await;
    let theirs = commit_as(&app, &other, &jansen).await;

    for caller in [&gina, &gina_alone] {
        assert_eq!(read(&app, &own, &held, caller).await, StatusCode::NOT_FOUND);
        let uids = composition_uids(&app, &own, caller).await;
        assert!(!uids.iter().any(|uid| uid.starts_with(&held)), "{uids:?}");
    }
    let uids = population_uids(&app, &gina).await;
    assert!(!uids.iter().any(|uid| uid.starts_with(&held)), "{uids:?}");
    assert!(uids.iter().any(|uid| uid.starts_with(&theirs)), "{uids:?}");
    assert_eq!(read(&app, &own, &held, &jansen).await, StatusCode::OK);
    assert_eq!(
        read(&app, &other, &theirs, &gina).await,
        StatusCode::OK,
        "a held composition of another person's EHR reads as before"
    );
    let uids = composition_uids(&app, &other, &gina).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&theirs)), "{uids:?}");

    let release = format!("{EXT}/ehr/{own}/versioned_composition/{held}/access-delay/release");
    let (status, body) = send(&app, "POST", &release, &gina, None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "held reads as absent: {body}"
    );
    let (status, body) = send(&app, "POST", &release, &jansen, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    let uids = population_uids(&app, &gina).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&held)), "{uids:?}");
    assert_eq!(
        recorded(&pool, "subject-namespace:demographic")
            .await
            .as_deref(),
        Some("gina"),
        "the read of Gina's own subject references is an access record"
    );
    let (request,): (Option<String>,) = sqlx::query_as(
        "SELECT request_id FROM audit.access_trail WHERE resource_id = $1 \
         ORDER BY chain_seq DESC LIMIT 1",
    )
    .bind("subject-namespace:demographic")
    .fetch_one(&pool)
    .await
    .expect("read the record");
    assert!(request.is_some(), "the record names its request");
    for caller in [&gina, &gina_alone] {
        assert_eq!(read(&app, &own, &held, caller).await, StatusCode::OK);
        let uids = composition_uids(&app, &own, caller).await;
        assert!(uids.iter().any(|uid| uid.starts_with(&held)), "{uids:?}");
    }
}

/// How many compositions of `ehr` an AQL query counts for `credential`.
async fn counted(app: &Router, ehr: &str, credential: &str) -> Value {
    let q = urlencoding::encode("SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c");
    let uri = format!("{BASE}/query/aql?q={q}&ehr_id={ehr}");
    let (status, body) = send(app, "GET", &uri, credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).expect("a RESULT_SET")["rows"][0][0].clone()
}

#[tokio::test]
async fn a_count_tells_the_person_of_no_held_composition() {
    let (_db, pool, _svc, app) = app_with(true, &[PROFESSIONAL, "gina"]).await;
    let jansen = staff(PROFESSIONAL, &["USER"]);
    let gina = staff("gina", &["USER"]);
    let own = own_ehr(&app, &pool, "gina", &jansen).await;
    let held = commit_as(&app, &own, &jansen).await;
    assert_eq!(counted(&app, &own, &gina).await, json!(0));
    let release = format!("{EXT}/ehr/{own}/versioned_composition/{held}/access-delay/release");
    let (status, body) = send(&app, "POST", &release, &jansen, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    assert_eq!(counted(&app, &own, &gina).await, json!(1));
}

/// The write of a restriction names the directives that cover nothing (#8158).
///
/// A composition held back from the person counts as none there, so the answer
/// does not tell them that a result waits; with no delay the directive covers
/// it.
#[tokio::test]
async fn a_write_of_the_settings_tells_the_person_of_no_held_composition() {
    for (delayed, named) in [(true, Some("directives[0]")), (false, None)] {
        let (_db, pool, svc, app) = Box::pin(app_with(delayed, &[PROFESSIONAL, "gina"])).await;
        let gina = staff("gina", &["USER"]);
        let jansen = staff(PROFESSIONAL, &["USER"]);
        let own = own_ehr(&app, &pool, "gina", &jansen).await;
        commit_as(&app, &own, &jansen).await;
        let person = common::bound_person(&pool, &common::logins_of(ISSUER), "gina")
            .await
            .expect("the login's PERSON is committed");
        let mut settings = common::access_settings("open", &[person]);
        let ehr = own.parse().expect("an EHR id");
        common::commit_access_settings(&svc, ehr, settings.clone()).await;
        let current = svc
            .ehr_object_latest_meta(ehr, ferroehr::service::ehr::object::EhrObject::Access)
            .await
            .expect("the EHR_ACCESS reads")
            .expect("a current version")
            .uid;
        let mut directive = common::access_directive("restriction", &[]);
        directive["data"] = json!([crate::access_category_http::category("Patient-Summaries")]);
        settings["directives"] = json!([directive]);
        let body = crate::ehr_access_write_http::ehr_access(&settings);
        let gina_commits = json!({ "_type": "PARTY_IDENTIFIED",
            "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": ISSUER, "id": "gina" }] });
        let set = crate::ehr_access_write_http::contribution_of(&body, &current, &gina_commits);
        let write = common::req("POST", format!("{BASE}/ehr/{own}/contribution"))
            .auth(&gina)
            .json(set.to_string());
        let (status, headers, body) = common::send(&app, write.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(
            headers.get("covers-nothing").and_then(|v| v.to_str().ok()),
            named,
            "delayed: {delayed}"
        );
    }
}

/// With the access-delay register off the person reads new data immediately (Art. 3(1))
/// and no hold may be placed.
#[tokio::test]
async fn a_deployment_without_the_delay_withholds_nothing() {
    let (_db, pool, _svc, app) = app(false).await;
    let (ehr, vo) = record(&app, &pool).await;
    assert_eq!(read(&app, &ehr, &vo, &patient(&ehr)).await, StatusCode::OK);
    let (status, body) = admin(&app, "access-delay", &json!({ "ehr_id": ehr, "vo_id": vo })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(read(&app, &ehr, &vo, &patient(&ehr)).await, StatusCode::OK);
}

/// A malformed EHR or object id is refused `400` on placing, releasing and
/// reading a hold, on the admin routes and the clinical release route alike.
#[tokio::test]
async fn a_malformed_id_is_refused_on_every_access_delay_route() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let cases = [
        (
            json!({ "ehr_id": "not-a-uuid", "vo_id": vo }),
            "invalid EHR id: not-a-uuid",
        ),
        (
            json!({ "ehr_id": ehr, "vo_id": "not-a-uuid" }),
            "invalid versioned object id: not-a-uuid",
        ),
    ];
    for path in ["access-delay", "access-delay/release"] {
        for (body, message) in &cases {
            let (status, answer) = admin(&app, path, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {body}: {answer}");
            assert!(answer.contains(message), "{path} {body}: {answer}");
        }
    }
    let (status, answer) = send(
        &app,
        "GET",
        &format!("{EXT}/admin/access-delay?ehr_id=not-a-uuid"),
        &professional(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "register: {answer}");
    assert!(answer.contains("invalid EHR id: not-a-uuid"), "{answer}");

    let release = format!("{EXT}/ehr/{ehr}/versioned_composition/not-a-uuid/access-delay/release");
    let (status, answer) = send(&app, "POST", &release, &professional(), None).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "clinical release: {answer}"
    );
    assert!(
        answer.contains("invalid versioned object id: not-a-uuid"),
        "{answer}"
    );
}

/// The delay turned off through another replica decides the person's next
/// read, whose first run judged the delay on the register as this replica
/// still held it: the read's own statement saw the newer policy revision, so
/// it runs once more behind the up-front confirm and the delay is judged on
/// the register then in force, as a read decided after the change is
/// (#6251).
#[tokio::test]
async fn a_delay_turned_off_elsewhere_decides_the_next_read() {
    let (_db, pool, _svc, app) = app(true).await;
    let (ehr, vo) = record(&app, &pool).await;
    let person = patient(&ehr);
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::NOT_FOUND);
    let elsewhere = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    elsewhere
        .put_policy_register(
            Register::AccessDelay,
            1,
            r#"{"enabled": false, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
        )
        .await
        .expect("turn the access delay off on another replica");
    assert_eq!(read(&app, &ehr, &vo, &person).await, StatusCode::OK);
}
