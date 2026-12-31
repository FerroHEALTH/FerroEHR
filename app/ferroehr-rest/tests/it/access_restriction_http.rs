// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHDS Art. 8 restriction of access by health professionals, end to end
//! over the assembled router (#3682), as a `restriction` directive of the
//! EHR's `EHR_ACCESS` the controller commits (#5510).
//!
//! Regulation (EU) 2025/327 Art. 8 lets a person restrict the access of health
//! professionals and healthcare providers to all or parts of their data and
//! keeps the restriction "not visible to healthcare providers"; Art. 11(5) lets
//! the restricted data be reached in the vital interest of the person, logged
//! for them (`docs/law/eu/ehds/text.html`). The tests assert that a restricted
//! composition and a restricted EHR answer every professional route as an
//! unknown one does, that a query and an export leave them out, that only a
//! caller the policy's emergency justification names, stating a reason,
//! reads them, with the justification and its reason on its record, and that
//! a later version without the directive brings them back. No openEHR spec governs restriction of access:
//! our own design/extension.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::party_binding::BindingMapping;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;
use crate::common::BASE;
use crate::common::EXT;

/// The header the default configuration reads the declared purpose from.
const PURPOSE: &str = "x-purpose-of-use";
/// The header the default configuration reads the reason for a justified
/// access from.
const REASON: &str = "x-access-reason";
/// The purpose that, with a reason, declares the medic's emergency, and the
/// reason the medic states.
const STATED: (&str, &str) = ("ETREAT", "Anaphylaxis%2C%20unresponsive");
/// A versioned-object id no composition holds.
const UNKNOWN_VO: &str = "11111111-2222-4333-8444-555555555555";
/// An EHR id no EHR holds.
const UNKNOWN_EHR: &str = "66666666-7777-4888-9999-000000000000";

/// The `persons` issuer of the medic, the one caller the policy's emergency
/// justification names.
pub(crate) const MEDICS: &str = "https://medics.example";

/// The credential of `name`: the medic's token of [`MEDICS`], or a Basic
/// user's.
fn basic(name: &str) -> String {
    use base64::Engine;
    if name == "medic" {
        let exp = jiff::Timestamp::now().as_second() + 3600;
        return common::bearer(&json!({
            "sub": "medic", "iss": MEDICS, "aud": "ferroehr", "exp": exp,
            "roles": ["USER"],
        }));
    }
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{name}:pw").as_bytes())
    )
}

/// An audited app with `TREAT` and `ETREAT` agreed purposes, Basic users for
/// an administrator and a clinician, a medic of [`MEDICS`], an access policy
/// whose emergency justification for `ETREAT` names the medic, and the IPS
/// template uploaded.
pub(crate) async fn app() -> (testkit::TestDb, PgPool, Router) {
    app_mapped(crate::party_binding_http::mapping()).await
}

/// [`app`] whose service binds logins by `mapping`.
pub(crate) async fn app_mapped(mapping: BindingMapping) -> (testkit::TestDb, PgPool, Router) {
    app_changed(|svc| svc.with_binding_mapping(mapping)).await
}

/// [`app`] whose service is changed by `change` before it serves.
pub(crate) async fn app_changed(
    change: impl FnOnce(FerroEhrService) -> FerroEhrService,
) -> (testkit::TestDb, PgPool, Router) {
    let (db, pool) = common::migrated_pool().await;
    let audit = AuditConfig {
        purpose_codes: vec!["TREAT".to_owned(), "ETREAT".to_owned()],
        ..common::local_audit()
    };
    let (sender, _handle): (_, AuditHandle) = start(audit, None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        change(common::binding_service(&pool))
            .with_audit(sender)
            .with_audit_store(AuditStore::new(pool.clone())),
    );
    let mut config = common::api_config(true);
    common::with_basic_users(
        &mut config,
        &svc,
        &pool,
        &[("root", &["ADMIN"]), ("clinician", &["USER"])],
    )
    .await;
    common::add_issuer(
        &mut config,
        ferrohealth_smart::config::IssuerEntry {
            jwks_file: common::jwks_file().display().to_string(),
            ..common::entry(MEDICS, "ferroehr")
        },
    );
    common::bind_issuer(&mut config, MEDICS);
    common::bind_subjects(&pool, &[(MEDICS, "medic")]).await;
    common::grant_to(
        &svc,
        &pool,
        "root",
        ferroehr::party_binding::grants::operation::Operation::WriteAccessPolicy,
    )
    .await;
    let medic = common::issuer_person(&pool, MEDICS, "medic").await;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let app = common::build_full(config, svc, authz, Observability::default()).await;
    put_policy(&app, medic).await;
    let (status, body) = send(
        &app,
        "POST",
        &format!("{BASE}/definition/template/adl1.4"),
        "root",
        None,
        Some(("application/xml", common::ips_opt_xml())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (db, pool, app)
}

/// Writes the controller's first policy as the administrator, whose
/// emergency justification for `ETREAT` names the `PERSON` `medic`.
async fn put_policy(app: &Router, medic: uuid::Uuid) {
    let archetype = "openEHR-EHR-ACCESS_POLICY.controller.v1";
    let policy = json!({
        "_type": "ACCESS_POLICY",
        "name": { "_type": "DV_TEXT", "value": "Hospital access policy" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "controller": { "_type": "PARTY_REF", "namespace": "demographic", "type": "ORGANISATION",
            "id": { "_type": "HIER_OBJECT_ID", "value": "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7" } },
        "care_relationship_required": false,
        "purpose_required": false,
        "justifications": [{ "_type": "ACCESS_JUSTIFICATION", "emergency": true,
            "purposes": [{ "_type": "DV_CODED_TEXT", "value": "emergency treatment",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "HL7_ActReason" },
                    "code_string": "ETREAT" } }],
            "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE", "party": {
                "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": medic.to_string() } } }] }]
    });
    let (status, _, body) = common::send(
        app,
        Request::put(format!("{EXT}/admin/access_policy"))
            .header(header::AUTHORIZATION, basic("root"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_NONE_MATCH, "*")
            .body(Body::from(policy.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "the policy: {body}");
}

/// Sends `method uri` as `user`, with an optional declared purpose and body.
/// [`STATED`] declares its purpose with its reason.
pub(crate) async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    user: &str,
    purpose: Option<&str>,
    body: Option<(&str, String)>,
) -> (StatusCode, String) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, basic(user))
        .header(header::ACCEPT, "application/json")
        .header("Prefer", "return=representation");
    if let Some(purpose) = purpose {
        match purpose.split_once('|') {
            Some((code, reason)) => {
                req = req.header(PURPOSE, code).header(REASON, reason);
            }
            None => req = req.header(PURPOSE, purpose),
        }
    }
    let req = match body {
        Some((content_type, body)) => req
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body)),
        None => req.body(Body::empty()),
    }
    .unwrap();
    common::send_body(app, req).await
}

/// Creates an EHR as the clinician and returns its id.
pub(crate) async fn ehr(app: &Router) -> String {
    let (status, body) = send(app, "POST", &format!("{BASE}/ehr"), "clinician", None, None).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let value: Value = serde_json::from_str(&body).expect("EHR json");
    value["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned()
}

/// Commits the IPS composition into `ehr` as the clinician; returns its
/// versioned-object id.
pub(crate) async fn commit(app: &Router, ehr: &str) -> String {
    let (status, headers, body) = common::send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::AUTHORIZATION, basic("clinician"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(common::ips_canonical_composition().to_string()))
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

/// The current `EHR_ACCESS` version uid and settings of `ehr`, as the admin
/// reads them.
pub(crate) async fn current_settings(app: &Router, ehr: &str) -> (String, Value) {
    let (status, body) = send(
        app,
        "GET",
        &format!("{EXT}/admin/ehr-access?ehr_id={ehr}"),
        "root",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "settings read: {body}");
    let read: Value = serde_json::from_str(&body).expect("settings json");
    let current = &read["versions"][0];
    (
        current["version_uid"]
            .as_str()
            .expect("version uid")
            .to_owned(),
        current["settings"].clone(),
    )
}

/// The admin commits `settings` for `ehr` over the version `preceding`.
pub(crate) async fn commit_settings(
    app: &Router,
    ehr: &str,
    preceding: &str,
    settings: &Value,
) -> (StatusCode, String) {
    send(
        app,
        "POST",
        &common::full("/admin/ehr-access"),
        "root",
        None,
        Some((
            "application/json",
            json!({ "ehr_id": ehr, "preceding_version_uid": preceding, "settings": settings })
                .to_string(),
        )),
    )
    .await
}

/// The admin records (`lift = false`) a restriction directive of `vo`, or of
/// the whole EHR, or lifts (`lift = true`) every restriction at that grain, by
/// committing a new `EHR_ACCESS` version on the person's instruction.
pub(crate) async fn mark(app: &Router, ehr: &str, vo: Option<&str>, lift: bool) {
    let (preceding, settings) = current_settings(app, ehr).await;
    let mut directives: Vec<Value> = settings["directives"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let grain = |directive: &Value| {
        directive["data"][0]["objects"][0]["id"]["value"]
            .as_str()
            .map(str::to_owned)
    };
    if lift {
        directives.retain(|directive| grain(directive).as_deref() != vo);
    } else {
        let objects: Vec<&str> = vo.into_iter().collect();
        directives.push(common::access_directive("restriction", &objects));
    }
    let (status, response) = commit_settings(
        app,
        ehr,
        &preceding,
        &common::directive_settings(&directives),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "lift={lift}: {response}");
}

/// The composition uids an AQL population query returns to `user`.
async fn composition_uids(app: &Router, user: &str, purpose: Option<&str>) -> Vec<String> {
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/query/aql"),
        user,
        purpose,
        Some((
            "application/json",
            json!({ "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c" }).to_string(),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "query: {body}");
    let result: Value = serde_json::from_str(&body).expect("RESULT_SET JSON");
    result["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The problem type of an error body.
pub(crate) fn error_kind(body: &str) -> Value {
    serde_json::from_str::<Value>(body).expect("an error body")["type"].clone()
}

/// A restricted composition answers every professional read as an unknown one
/// does, leaves the query result and the export, and comes back on a lift.
#[tokio::test]
async fn a_restricted_composition_reads_as_absent_until_lifted() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let kept = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let read = |vo: String| {
        let app = app.clone();
        let ehr = ehr.clone();
        async move {
            send(
                &app,
                "GET",
                &format!("{BASE}/ehr/{ehr}/composition/{vo}"),
                "clinician",
                None,
                None,
            )
            .await
        }
    };
    assert_eq!(read(hidden.clone()).await.0, StatusCode::OK);

    mark(&app, &ehr, Some(&hidden), false).await;

    let (status, body) = read(hidden.clone()).await;
    let (unknown_status, unknown_body) = read(UNKNOWN_VO.to_owned()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(status, unknown_status);
    assert_eq!(error_kind(&body), error_kind(&unknown_body));
    for member in ["required_role", "roles"] {
        let told: Value = serde_json::from_str(&body).expect("an error body");
        assert!(told.get(member).is_none(), "{member} is told: {body}");
    }
    assert!(!body.to_lowercase().contains("restrict"), "{body}");
    for path in [
        format!("{BASE}/ehr/{ehr}/versioned_composition/{hidden}"),
        format!("{BASE}/ehr/{ehr}/versioned_composition/{hidden}/revision_history"),
    ] {
        let (status, body) = send(&app, "GET", &path, "clinician", None, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
    }
    let (status, body) = send(
        &app,
        "DELETE",
        &format!("{BASE}/ehr/{ehr}/composition/{hidden}::local.ehrbase.org::1"),
        "clinician",
        None,
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a write is refused as absent: {body}"
    );

    let uids = composition_uids(&app, "clinician", None).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&kept)), "{uids:?}");
    assert!(
        !uids.iter().any(|uid| uid.starts_with(&hidden)),
        "the query leaves the restricted composition out: {uids:?}"
    );
    let (status, export) = send(
        &app,
        "GET",
        &format!("{EXT}/message/export/{ehr}"),
        "clinician",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "export: {export}");
    assert!(!export.contains(&hidden), "the export leaves it out");
    assert!(export.contains(&kept), "the export keeps the rest");

    mark(&app, &ehr, Some(&hidden), true).await;
    assert_eq!(
        read(hidden.clone()).await.0,
        StatusCode::OK,
        "a lift brings it back"
    );
    let uids = composition_uids(&app, "clinician", None).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&hidden)), "{uids:?}");
}

/// A whole-EHR restriction makes the EHR answer as an unknown EHR does, by id,
/// in a scoped query, and for a write, and keeps its compositions out of a
/// population query; the admin still reads the restriction in the settings.
#[tokio::test]
async fn a_restricted_ehr_reads_as_absent() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &ehr).await;
    mark(&app, &ehr, None, false).await;

    let (status, body) = send(
        &app,
        "GET",
        &format!("{BASE}/ehr/{ehr}"),
        "clinician",
        None,
        None,
    )
    .await;
    let (unknown_status, unknown_body) = send(
        &app,
        "GET",
        &format!("{BASE}/ehr/{UNKNOWN_EHR}"),
        "clinician",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(status, unknown_status);
    assert_eq!(error_kind(&body), error_kind(&unknown_body));

    let (status, body) = send(
        &app,
        "GET",
        &format!(
            "{BASE}/query/aql?q={}&ehr_id={ehr}",
            urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c")
        ),
        "clinician",
        None,
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a scoped query names no such EHR: {body}"
    );

    let (status, body) = send(
        &app,
        "POST",
        &format!("{BASE}/ehr/{ehr}/composition"),
        "clinician",
        None,
        Some((
            "application/json",
            common::ips_canonical_composition().to_string(),
        )),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a write to it is refused as absent: {body}"
    );

    let uids = composition_uids(&app, "clinician", None).await;
    assert!(!uids.iter().any(|uid| uid.starts_with(&vo)), "{uids:?}");

    let (_, settings) = current_settings(&app, &ehr).await;
    let directives = settings["directives"].as_array().expect("directives");
    assert_eq!(directives.len(), 1, "{settings}");
    assert_eq!(
        directives[0]["kind"]["defining_code"]["code_string"],
        json!("restriction")
    );
}

/// What `answer` says of the EHR `ehr`, its headers included, without the name of
/// it and of the request.
fn said(
    (status, headers, body): (StatusCode, http::HeaderMap, String),
    ehr: &str,
) -> (StatusCode, Vec<(String, String)>, Value) {
    let mut body: Value =
        serde_json::from_str(&body.replace(ehr, "EHR_ID")).expect("an error body");
    body.as_object_mut().expect("an object").remove("instance");
    let mut kept: Vec<(String, String)> = headers
        .iter()
        .filter(|(name, _)| **name != header::DATE && name.as_str() != "x-request-id")
        .map(|(name, value)| {
            let value = value.to_str().expect("a text header");
            (name.to_string(), value.replace(ehr, "EHR_ID"))
        })
        .collect();
    kept.sort();
    (status, kept, body)
}

/// An export of a restricted EHR and an import into it answer as those of an EHR
/// nobody holds do, word for word and header for header (EHDS Art. 8).
#[tokio::test]
async fn an_extract_of_a_restricted_ehr_answers_as_one_of_an_unknown_ehr() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let hidden = ehr(&app).await;
    commit(&app, &hidden).await;
    mark(&app, &hidden, None, false).await;
    let extract = crate::smart_extract_http::extract(&[]).to_string();
    let mut answers = Vec::new();
    for ehr in [hidden.as_str(), UNKNOWN_EHR] {
        let spec = json!({
            "_type": "EXTRACT_SPEC",
            "extract_type": { "_type": "DV_CODED_TEXT", "value": "openEHR EHR",
                "defining_code": { "_type": "CODE_PHRASE", "code_string": "803",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } },
            "include_multimedia": false, "priority": 0, "link_depth": 0,
            "manifest": { "_type": "EXTRACT_MANIFEST", "entities": [
                { "_type": "EXTRACT_ENTITY_MANIFEST", "extract_id_key": ehr, "ehr_id": ehr }] }
        })
        .to_string();
        let mut of_ehr = Vec::new();
        for (method, path, body) in [
            ("GET", format!("{EXT}/message/export/{ehr}"), None),
            ("POST", format!("{EXT}/message/export"), Some(spec)),
            (
                "POST",
                format!("{EXT}/message/import/{ehr}"),
                Some(extract.clone()),
            ),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(&path)
                .header(header::AUTHORIZATION, basic("clinician"))
                .header(header::ACCEPT, "application/json")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.map_or_else(Body::empty, Body::from))
                .unwrap();
            let answer = common::send(&app, request).await;
            assert_eq!(
                answer.0,
                StatusCode::NOT_FOUND,
                "{method} {path}: {}",
                answer.2
            );
            of_ehr.push(said(answer, ehr));
        }
        answers.push(of_ehr);
    }
    assert_eq!(answers[0], answers[1], "hidden and unknown read alike");
}

/// The log of a restricted EHR stays open to a reviewer (EHDS Annex II 3.3):
/// a query scoped to the EHR answers `404`, as every read of it does, and one
/// that names the EHR in its `WHERE` reads the entries, while a clinician is
/// refused either way.
#[tokio::test]
async fn a_reviewer_reads_the_log_of_a_restricted_ehr() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    commit(&app, &ehr).await;
    mark(&app, &ehr, None, false).await;
    crate::access_log_reads_http::stored(&pool, 1, |entry| entry["ehr_id"]["value"] == json!(ehr))
        .await;
    let scoped = crate::access_log_reads_http::log_of(&ehr, None);
    let unscoped = scoped.replace(&format!("ehr_id={ehr}&"), "");
    let (status, body) = send(&app, "GET", &scoped, "root", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = send(&app, "GET", &unscoped, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result: Value = serde_json::from_str(&body).expect("a result set");
    let entries = crate::access_log_reads_http::entries(&result);
    assert!(!entries.is_empty(), "{body}");
    assert!(
        entries
            .iter()
            .all(|entry| entry["ehr_id"]["value"] == json!(ehr)),
        "{body}"
    );
    let (status, body) = send(&app, "GET", &unscoped, "clinician", None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

/// The EHR ids a page of the newest records holds for `user` in AQL.
async fn listed_records(app: &Router, user: &str) -> Vec<Value> {
    let aql = "SELECT e/ehr_id/value FROM EHR e ORDER BY e/time_created/value DESC LIMIT 50";
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/query/aql"),
        user,
        None,
        Some(("application/json", json!({ "q": aql }).to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{user}: {body}");
    let result: Value = serde_json::from_str(&body).expect("RESULT_SET JSON");
    result["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].clone())
        .collect()
}

/// A page of records in AQL leaves a wholly restricted EHR out for an
/// administrator as for a clinician, and holds it again once it is lifted.
///
/// EHDS Art. 8 lets a person restrict the access of professionals to all of
/// their data. That an administrator who lists patients is one of them is our
/// own design (#8418); the controller's own route still reads the settings.
#[tokio::test]
async fn a_page_of_records_leaves_a_restricted_ehr_out_for_an_administrator_too() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let open = ehr(&app).await;
    let hidden = ehr(&app).await;
    for user in ["root", "clinician"] {
        let page = listed_records(&app, user).await;
        assert_eq!(page, vec![json!(hidden), json!(open)], "{user}: both");
    }
    mark(&app, &hidden, None, false).await;
    for user in ["root", "clinician"] {
        let page = listed_records(&app, user).await;
        assert_eq!(page, vec![json!(open)], "{user}: the open one alone");
    }
    mark(&app, &hidden, None, true).await;
    let page = listed_records(&app, "root").await;
    assert_eq!(page, vec![json!(hidden), json!(open)], "lifted");
}

/// Only the caller the emergency justification names, declaring its purpose
/// with a reason, reads restricted data, and that access carries the
/// justification and the reason. A caller it does not name, or with no
/// purpose, reads it as absent, and the purpose without a reason is refused
/// for the reason, as on data nobody restricted, so nothing says the data are
/// restricted.
#[tokio::test]
async fn only_an_emergency_access_reads_restricted_data_and_is_marked() {
    let (_db, pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let vo = commit(&app, &ehr).await;
    mark(&app, &ehr, Some(&vo), false).await;
    let path = format!("{BASE}/ehr/{ehr}/composition/{vo}");
    let stated = format!("{}|{}", STATED.0, STATED.1);

    for (user, purpose) in [
        ("clinician", Some(stated.as_str())),
        ("medic", None),
        ("medic", Some("TREAT")),
    ] {
        let (status, body) = send(&app, "GET", &path, user, purpose, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{user} {purpose:?}: {body}");
    }
    let (status, body) = send(&app, "GET", &path, "medic", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no reason: {body}");
    let refused: Value = serde_json::from_str(&body).expect("a problem body");
    assert_eq!(refused["refusal"], json!("refused-reason-missing"));
    assert!(!body.contains("restricted"), "nothing says why: {body}");
    let (status, body) = send(&app, "GET", &path, "medic", Some(&stated), None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the emergency access reads it: {body}"
    );
    let uids = composition_uids(&app, "medic", Some(&stated)).await;
    assert!(uids.iter().any(|uid| uid.starts_with(&vo)), "{uids:?}");

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let marked: Option<Option<Value>> = sqlx::query_scalar(
            "SELECT justification FROM audit.access_trail \
             WHERE operation = 'composition_get' AND outcome = 0 AND principal = 'medic' \
             ORDER BY chain_seq DESC LIMIT 1",
        )
        .fetch_optional(&pool)
        .await
        .expect("read the trail");
        if let Some(marked) = marked {
            assert_eq!(
                marked,
                Some(json!({ "kind": "emergency", "reason": "Anaphylaxis, unresponsive" })),
                "the emergency access carries the justification and its reason"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the emergency read was not recorded"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A malformed EHR id is refused `400` naming it, on recording, lifting and
/// reading an access restriction alike, and a restriction naming an object by
/// an id that names no versioned object is refused `422` naming it, content
/// that reads but breaks a rule (RFC 9110 §15.5.21); nothing is committed.
#[tokio::test]
async fn a_malformed_id_is_refused_on_every_restriction_route() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let (preceding, _) = current_settings(&app, &ehr).await;
    let whole = common::directive_settings(&[common::access_directive("restriction", &[])]);
    for settings in [whole, common::directive_settings(&[])] {
        let (status, answer) = commit_settings(&app, "not-a-uuid", &preceding, &settings).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert!(answer.contains("invalid EHR id: not-a-uuid"), "{answer}");
    }
    let object =
        common::directive_settings(&[common::access_directive("restriction", &["not-a-uuid"])]);
    let (status, answer) = commit_settings(&app, &ehr, &preceding, &object).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(
        answer.contains("not-a-uuid") && answer.contains("names no versioned object"),
        "{answer}"
    );
    assert_eq!(
        current_settings(&app, &ehr).await.0,
        preceding,
        "nothing is committed"
    );
    let (status, answer) = send(
        &app,
        "GET",
        &format!("{EXT}/admin/ehr-access?ehr_id=not-a-uuid"),
        "root",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "register: {answer}");
    assert!(answer.contains("invalid EHR id: not-a-uuid"), "{answer}");
}

/// The tags `GET /ehr/{ehr_id}/tags` lists the clinician, each as the object
/// it is on and its value.
async fn listed_tags(app: &Router, ehr: &str) -> Vec<(String, String)> {
    let path = format!("{BASE}/ehr/{ehr}/tags");
    let (status, body) = send(app, "GET", &path, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "tags: {body}");
    let tags: Vec<Value> = serde_json::from_str(&body).expect("a list of tags");
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    tags.iter()
        .map(|tag| (text(&tag["target"]["value"]), text(&tag["value"])))
        .collect()
}

/// Runs `aql` over `ehr` as the clinician; its rows.
async fn queried_rows(app: &Router, ehr: &str, aql: &str) -> Vec<Value> {
    let query = json!({ "q": aql, "query_parameters": { "ehr_id": ehr } }).to_string();
    let path = format!("{BASE}/query/aql");
    let body = Some(("application/json", query));
    let (status, body) = send(app, "POST", &path, "clinician", None, body).await;
    assert_eq!(status, StatusCode::OK, "{aql}: {body}");
    let answer: Value = serde_json::from_str(&body).expect("a result set");
    answer["rows"].as_array().expect("rows").clone()
}

/// The CONTRIBUTIONs AQL answers the clinician: their uids, newest first,
/// and their count.
async fn listed_contributions(app: &Router, ehr: &str) -> (Vec<String>, u64) {
    let rows = queried_rows(
        app,
        ehr,
        "SELECT v/contribution/id/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
         WHERE e/ehr_id/value = $ehr_id ORDER BY v/commit_audit/time_committed/value DESC",
    )
    .await;
    let mut uids: Vec<String> = Vec::new();
    for row in &rows {
        let uid = row[0].as_str().expect("a uid").to_owned();
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }
    let counted = queried_rows(
        app,
        ehr,
        "SELECT COUNT(DISTINCT v/contribution/id/value) \
         FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] WHERE e/ehr_id/value = $ehr_id",
    )
    .await;
    (uids, counted[0][0].as_u64().expect("a count"))
}

/// The lists of a record hold what each entry's own read serves the caller:
/// the tags of the compositions it may read, and the CONTRIBUTIONs of the
/// versions it may read, counted alike. Each opens but the one that created
/// the EHR: it commits the `EHR_ACCESS` beside the `EHR_STATUS`, so its own
/// read answers this caller as an unknown one does.
#[tokio::test]
async fn the_lists_of_a_record_follow_the_access_decision() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let kept = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let (before, _) = listed_contributions(&app, &ehr).await;
    let of_hidden = before.first().expect("the newest contribution").clone();
    for (vo, value) in [(&kept, "kept"), (&hidden, "hidden")] {
        let (status, body) = send(
            &app,
            "PUT",
            &format!("{BASE}/ehr/{ehr}/composition/{vo}/tags"),
            "clinician",
            None,
            Some((
                "application/json",
                json!([{ "key": "topic", "value": value }]).to_string(),
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "tag {value}: {body}");
    }
    assert_eq!(listed_tags(&app, &ehr).await.len(), 2, "both before");

    mark(&app, &ehr, Some(&hidden), false).await;

    let tags = listed_tags(&app, &ehr).await;
    assert_eq!(tags, [(kept.clone(), "kept".to_owned())], "the tags");
    let (uids, total) = listed_contributions(&app, &ehr).await;
    assert!(!uids.contains(&of_hidden), "the composition's: {uids:?}");
    let expected: Vec<String> = before
        .iter()
        .filter(|uid| **uid != of_hidden)
        .cloned()
        .collect();
    assert_eq!(uids, expected, "those before, and none on the settings");
    assert_eq!(
        usize::try_from(total).ok(),
        Some(uids.len()),
        "the total counts what is listed"
    );
    let read = |uid: String| {
        let (app, path) = (app.clone(), format!("{BASE}/ehr/{ehr}/contribution/{uid}"));
        async move { send(&app, "GET", &path, "clinician", None, None).await }
    };
    let (creation, opened) = uids.split_last().expect("the creation of the EHR");
    assert_eq!(opened.len(), 1, "the kept composition's: {opened:?}");
    for uid in opened {
        let (status, body) = read(uid.clone()).await;
        assert_eq!(status, StatusCode::OK, "a listed one opens: {body}");
        let contribution: Value = serde_json::from_str(&body).expect("a contribution");
        let versions = contribution["versions"].as_array().expect("versions");
        assert!(!versions.is_empty(), "with its versions: {body}");
    }
    let (status, body) = read(of_hidden.clone()).await;
    let (unknown_status, unknown_body) = read(UNKNOWN_VO.to_owned()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(status, unknown_status);
    assert_eq!(error_kind(&body), error_kind(&unknown_body));
    let (status, body) = read(creation.clone()).await;
    assert_eq!(status, unknown_status, "the creation of the EHR: {body}");
    assert_eq!(error_kind(&body), error_kind(&unknown_body));

    mark(&app, &ehr, Some(&hidden), true).await;
    assert_eq!(listed_tags(&app, &ehr).await.len(), 2, "both after a lift");
    let (uids, _) = listed_contributions(&app, &ehr).await;
    assert_eq!(uids, before, "all after a lift");
}

/// The versions an AQL query names no class for follow the access decision
/// too: those of a composition the caller may not read are left out, and
/// neither the row nor a count tells of them.
#[tokio::test]
async fn versions_of_no_named_class_follow_the_access_decision() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let kept = commit(&app, &ehr).await;
    let hidden = commit(&app, &ehr).await;
    let answered = |aql: &'static str| {
        let app = app.clone();
        async move {
            let (status, body) = send(
                &app,
                "POST",
                &format!("{BASE}/query/aql"),
                "clinician",
                None,
                Some(("application/json", json!({ "q": aql }).to_string())),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{aql}: {body}");
            let result: Value = serde_json::from_str(&body).expect("RESULT_SET JSON");
            result["rows"].as_array().expect("rows").clone()
        }
    };
    let versions = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]";
    let count = "SELECT COUNT(*) FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]";
    let of = |rows: &[Value], vo: &str| {
        rows.iter()
            .filter(|row| row[0].as_str().is_some_and(|uid| uid.starts_with(vo)))
            .count()
    };
    let before = answered(versions).await;
    assert_eq!((of(&before, &kept), of(&before, &hidden)), (1, 1), "before");

    mark(&app, &ehr, Some(&hidden), false).await;
    let after = answered(versions).await;
    assert_eq!((of(&after, &kept), of(&after, &hidden)), (1, 0), "after");
    assert_eq!(answered(count).await, [json!([after.len()])], "the count");
}

/// The answer to `method` on the tags of the composition `vo` as the
/// clinician, a `PUT` naming a state of the list in `If-Match`: the status,
/// whether it carries an `ETag`, and the kind of the error.
async fn tags_of(app: &Router, ehr: &str, vo: &str, method: &str) -> (StatusCode, bool, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("{BASE}/ehr/{ehr}/composition/{vo}/tags"))
        .header(header::AUTHORIZATION, basic("clinician"))
        .header(header::ACCEPT, "application/json");
    let body = if method == "PUT" {
        request = request
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, "W/\"0000\"");
        Body::from(json!([{ "key": "topic", "value": "new" }]).to_string())
    } else {
        Body::empty()
    };
    let (status, headers, body) = common::send(app, request.body(body).unwrap()).await;
    let kind = if status.is_success() {
        Value::Null
    } else {
        error_kind(&body)
    };
    (status, headers.contains_key(header::ETAG), kind)
}

/// The `ETag` of a tag list belongs to the list of one object, and a caller
/// who may not read the object is given neither it nor the `412` of a state
/// that moved: both answers are those of an unknown object. The list of the
/// whole record carries none, so nothing in it counts what is left out.
#[tokio::test]
async fn the_state_of_a_tag_list_is_told_to_its_readers_alone() {
    let (_db, _pool, app) = Box::pin(app()).await;
    let ehr = ehr(&app).await;
    let hidden = commit(&app, &ehr).await;
    let (status, tagged, _) = tags_of(&app, &ehr, &hidden, "GET").await;
    assert_eq!((status, tagged), (StatusCode::OK, true), "to a reader");
    let (status, ..) = tags_of(&app, &ehr, &hidden, "PUT").await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "to a reader");

    mark(&app, &ehr, Some(&hidden), false).await;
    for method in ["GET", "PUT"] {
        let told = tags_of(&app, &ehr, &hidden, method).await;
        assert_eq!((told.0, told.1), (StatusCode::NOT_FOUND, false), "{method}");
        let unknown = tags_of(&app, &ehr, UNKNOWN_VO, method).await;
        assert_eq!(told, unknown, "{method}, as for an unknown object");
    }
    let request = Request::get(format!("{BASE}/ehr/{ehr}/tags"))
        .header(header::AUTHORIZATION, basic("clinician"))
        .header(header::ACCEPT, "application/json")
        .body(Body::empty())
        .unwrap();
    let (status, headers, body) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!headers.contains_key(header::ETAG), "of the whole record");
}
