// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHDS priority category of every access record, end to end over the
//! assembled router and the local Audit Record Repository (#3621).
//!
//! Regulation (EU) 2025/327 Annex II 3.2(c) asks the logging component for
//! "the categories of data accessed", and Art. 14(1) names the priority
//! categories (`docs/law/eu/ehds/text.html`). The deployment declares which
//! templates and archetypes hold which category (`[audit.categories]`); the
//! record is classified at access from what was served, template first, then
//! root archetype, and from the query's positive constraints where the answer
//! carries no object. No openEHR spec governs the classification — our own
//! design/extension.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::management::{AccessLevel, EndpointLevels, ManagementConfig};
use ferroehr::config::rest::ApiConfig;
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::categories::CategoryMapConfig;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

use crate::common;
use crate::common::{etag_uid, ips_opt_xml, send};

const BASE: &str = "/ferroehr/rest/openehr/v1";
const IPS: &str = "International Patient Summary";
const ENCOUNTER: &str = "openEHR-EHR-COMPOSITION.encounter.v1";
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";
/// The root archetype of the IPS composition as the composition writes it:
/// identifiers are case-preserving through persistence (BASE `base_types`
/// master05 §Composite Identifiers and Case), and the evidence keeps the id as
/// the stored composition names it.
const HEALTH_SUMMARY: &str = "openEHR-EHR-COMPOSITION.health_summary.v1";
/// The code system of the Art. 14(1) priority categories, HL7 Europe's
/// `EEHRxFDocumentPriorityCategoryCS`, as `ehds-logging` writes it.
const PRIORITY: &str =
    "http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs";

/// The stored token of the priority category `code`.
fn token(code: &str) -> String {
    format!("{PRIORITY}|{code}")
}

/// The archetype map every case runs under, beside any template entries.
fn map(templates: &Value) -> Value {
    json!({
        "templates": templates,
        "archetypes": {
            "openEHR-EHR-COMPOSITION.encounter.v1": ["Laboratory-Reports"],
            "openEHR-EHR-COMPOSITION.report.v1": ["Medical-Imaging"],
            "openEHR-EHR-COMPOSITION.discharge.v1": ["Discharge-Reports"],
            "openEHR-EHR-OBSERVATION.imaging_exam_result.v0": ["Medical-Imaging"]
        }
    })
}

/// A minimal valid templateless COMPOSITION rooted at `archetype`.
fn composition(archetype: &str) -> Value {
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "category test" },
        "language": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
            "code_string": "en"
        },
        "territory": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
            "code_string": "NL"
        },
        "category": {
            "_type": "DV_CODED_TEXT",
            "value": "event",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "433"
            }
        },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "category tester" }
    })
}

/// The IPS canonical composition, its stored `uid` removed.
fn ips_composition() -> Value {
    let text = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json",
    ))
    .expect("ips_canonical.json vendored in openehr-its");
    let mut value: Value = serde_json::from_str(&text).expect("valid canonical composition");
    value.as_object_mut().unwrap().remove("uid");
    value
}

fn config() -> AppConfig {
    AppConfig {
        server: common::server(),
        api: ApiConfig {
            openapi_ui: AccessLevel::Off,
            ..Default::default()
        },
        auth: common::auth_off(),
        ..Default::default()
    }
}

/// An audited app over a fresh database with the local store on and `map` in
/// force, the IPS template uploaded and one EHR created; returns the EHR id.
async fn app(
    map: Value,
    observability: Observability,
) -> (testkit::TestDb, PgPool, Router, String) {
    let (db, pool) = common::migrated_pool().await;
    let categories: CategoryMapConfig = serde_json::from_value(map).expect("the map parses");
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
            .with_audit(sender),
    );
    svc.put_policy_register(
        Register::AuditCategories,
        0,
        &serde_json::to_string(&categories).expect("the map serializes"),
    )
    .await
    .expect("the category register takes the map");
    let app = common::build_full(config(), svc, None, observability).await;
    let (status, _, body) = send(
        &app,
        Request::post(format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(Body::from(ips_opt_xml()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let (status, headers, _) = send(
        &app,
        Request::post(format!("{BASE}/ehr"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create");
    let ehr = etag_uid(&headers);
    (db, pool, app, ehr)
}

/// Commit a canonical composition; returns its versioned-object id.
async fn commit(app: &Router, ehr: &str, body: &Value) -> String {
    let (status, headers, text) = send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {text}");
    etag_uid(&headers).split("::").next().unwrap().to_owned()
}

/// Run an ad-hoc AQL query.
async fn query(app: &Router, aql: &str) {
    let (status, _, text) = send(
        app,
        Request::post(format!("{BASE}/query/aql"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "q": aql }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "query {aql}: {text}");
}

/// One stored classification.
#[derive(Debug)]
struct Classified {
    categories: Value,
    basis: Option<String>,
    evidence: Value,
    digest: Option<String>,
    fhir: Value,
}

/// The classification of the newest record of `operation` on `resource_class`,
/// polled until the drain has written it, as the record's projection computes
/// it.
async fn classified(pool: &PgPool, operation: &str, resource_class: &str) -> Classified {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let found: Option<(String, i64)> = sqlx::query_as(
            "SELECT chain, chain_seq FROM audit.access_trail \
             WHERE operation = $1 AND resource_class = $2 \
             ORDER BY stored_at DESC, chain_seq DESC LIMIT 1",
        )
        .bind(operation)
        .bind(resource_class)
        .fetch_optional(pool)
        .await
        .expect("read the trail");
        if let Some((chain, chain_seq)) = found {
            let named = ferroehr::system_log::store::chains::AuditChain::named(&chain)
                .expect("a chain the trail names");
            let (event, _) = ferroehr::system_log::store::AuditStore::new(pool.clone())
                .record(named, chain_seq)
                .await
                .expect("read the record")
                .expect("the record is stored");
            let category = event.category.as_ref();
            let fhir = common::rendered_audit_event(pool, &chain, chain_seq).await;
            return Classified {
                categories: category.map_or(Value::Null, |c| json!(c.stored_categories())),
                basis: category.map(|c| c.read_from.code().to_owned()),
                evidence: category.map_or(Value::Null, |c| json!(c.stored_evidence())),
                digest: event.category_map_digest.map(|digest| digest.to_string()),
                fhir,
            };
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no {operation} record on {resource_class} landed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A query serving two categories records both, on the statement record and
/// on the record of the EHR that disclosed them, with the map's digest and the
/// FHIR entity details beside them.
#[tokio::test]
async fn a_multi_category_query_records_every_category_it_served() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    commit(&app, &ehr, &composition(ENCOUNTER)).await;
    commit(&app, &ehr, &composition(REPORT)).await;

    query(&app, "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c").await;

    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(
        statement.categories,
        json!([token("Laboratory-Reports"), token("Medical-Imaging")])
    );
    assert_eq!(statement.basis.as_deref(), Some("returned"));
    assert_eq!(statement.evidence, json!([ENCOUNTER, REPORT]));
    let digest = statement.digest.expect("the map digest");
    assert!(digest.starts_with("sha256:"), "{digest}");
    let entities = statement.fhir["entity"].as_array().expect("entities");
    let category_entity = entities
        .iter()
        .find(|e| e["name"] == "ehds-categories")
        .expect("the FHIR rendering carries the categories");
    let details = category_entity["detail"].as_array().expect("details");
    assert!(
        details
            .iter()
            .any(|d| d["type"] == "ehds-category" && d["valueString"] == token("Medical-Imaging")),
        "{category_entity}"
    );
    assert!(
        details
            .iter()
            .any(|d| d["type"] == "category-map-digest" && d["valueString"] == digest.as_str()),
        "{category_entity}"
    );

    let per_ehr = classified(&pool, "query_execute_adhoc_query_body", "ehr").await;
    assert_eq!(
        per_ehr.categories,
        json!([token("Laboratory-Reports"), token("Medical-Imaging")])
    );
}

/// The record of a query that served two patients names each patient by a
/// member, and each member carries the categories of its own patient's data
/// and none the query read from the other's: only patient B holds a
/// medical-imaging report, and patient A's record of the query never shows
/// it (EHDS Art. 9(2), GDPR Art. 9(1)), while it shows A's laboratory report
/// (EHDS Annex II 3.2(c)). The request's own record keeps every category it
/// served.
#[tokio::test]
async fn a_member_shows_its_own_patients_categories_and_never_another_patients() {
    let (_db, pool, app, patient_a) = app(map(&json!({})), Observability::default()).await;
    let (status, headers, _) = send(
        &app,
        Request::post(format!("{BASE}/ehr"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create");
    let patient_b = etag_uid(&headers);
    commit(&app, &patient_a, &composition(ENCOUNTER)).await;
    commit(&app, &patient_b, &composition(REPORT)).await;

    query(&app, "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c").await;

    classified(&pool, "query_execute_adhoc_query_body", "query").await;
    let groups: Vec<i64> = sqlx::query_scalar(
        "SELECT e.id FROM audit.access_log_entry e \
          WHERE EXISTS (SELECT 1 FROM audit.access_log_member m WHERE m.entry_id = e.id)",
    )
    .fetch_all(&pool)
    .await
    .expect("read the grouped entries");
    let [group] = groups.as_slice() else {
        panic!("one entry for the request: {groups:?}");
    };
    let (statement, _) = ferroehr::system_log::store::AuditStore::new(pool.clone())
        .record(
            ferroehr::system_log::store::chains::AuditChain::AccessLog,
            *group,
        )
        .await
        .expect("read the request's record")
        .expect("the request's record is stored");
    assert_eq!(
        statement
            .category
            .as_ref()
            .map(|category| json!(category.stored_categories())),
        Some(json!([
            token("Laboratory-Reports"),
            token("Medical-Imaging")
        ])),
        "the request's record keeps every category it served"
    );
    for (patient, own, other) in [
        (
            &patient_a,
            ("Laboratory-Reports", ENCOUNTER),
            ("Medical-Imaging", REPORT),
        ),
        (
            &patient_b,
            ("Medical-Imaging", REPORT),
            ("Laboratory-Reports", ENCOUNTER),
        ),
    ] {
        let (chain_seq, subject_document): (i64, String) = sqlx::query_as(
            "SELECT r.chain_seq, audit.access_log_member_document( \
                    audit.access_log_document(r.content, sh.content, r.record_type, r.uid, \
                        r.time_recorded, r.ehr_id, r.request_id, r.resource_id), \
                    r.member_subject, r.member_namespace, r.member_failed, r.member_count, \
                    r.member_categories)::text \
               FROM audit.access_log_record r \
               LEFT JOIN audit.access_log_shared sh ON sh.digest = r.shared \
              WHERE r.ehr_id = $1::uuid AND r.member_group IS NOT NULL",
        )
        .bind(patient.as_str())
        .fetch_one(&pool)
        .await
        .expect("the patient's member of the query's record");
        let fhir = common::rendered_audit_event(&pool, "access_log", chain_seq).await;
        let rendered = fhir.to_string();
        assert!(
            !rendered.contains(other.0),
            "a member carries no category of the other patient: {rendered}"
        );
        assert!(
            subject_document.contains(own.1) && !subject_document.contains(other.1),
            "the AQL view of a member carries its own patient's content only: {subject_document}"
        );
        let (record, _) = ferroehr::system_log::store::AuditStore::new(pool.clone())
            .record(
                ferroehr::system_log::store::chains::AuditChain::AccessLog,
                chain_seq,
            )
            .await
            .expect("read the member")
            .expect("the member is stored");
        assert_eq!(
            record
                .category
                .as_ref()
                .map(|category| json!(category.stored_categories())),
            Some(json!([token(own.0)])),
            "a member keeps its own patient's categories"
        );
        assert_eq!(record.ehr_id.as_deref(), Some(patient.as_str()));
    }
}

/// A template the map does not name, on a root archetype it does not name
/// either, is recorded `unclassified` with both ids as evidence, in the
/// comparison form the map is read in, and the read is served.
#[tokio::test]
async fn an_unmapped_template_is_unclassified_with_its_ids_as_evidence() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    let vo = commit(&app, &ehr, &ips_composition()).await;
    let (status, _, _) = send(
        &app,
        Request::get(format!("{BASE}/ehr/{ehr}/composition/{vo}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "an unclassified read is never refused"
    );

    let read = classified(&pool, "composition_get", "composition").await;
    assert_eq!(read.categories, json!(["unclassified"]));
    assert_eq!(read.basis.as_deref(), Some("returned"));
    assert_eq!(read.evidence, json!([IPS, HEALTH_SUMMARY]));
}

/// With no template and no archetype declared, the map FerroEHR ships applies,
/// so a read of an International Patient Summary is recorded as a patient
/// summary instead of `unclassified` (EHDS Annex II 3.2(c)).
#[tokio::test]
async fn the_shipped_map_classifies_an_undeclared_deployment() {
    let (_db, pool, app, ehr) = app(json!({}), Observability::default()).await;
    let vo = commit(&app, &ehr, &ips_composition()).await;
    let (status, _, _) = send(
        &app,
        Request::get(format!("{BASE}/ehr/{ehr}/composition/{vo}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let read = classified(&pool, "composition_get", "composition").await;
    assert_eq!(read.categories, json!([token("Patient-Summaries")]));
    assert_eq!(read.basis.as_deref(), Some("returned"));
    assert_eq!(read.evidence, json!([IPS, HEALTH_SUMMARY]));
}

/// A leaf-only answer of a `DISTINCT` projection carries no object, so the
/// query's positive archetype constraint classifies it.
#[tokio::test]
async fn a_leaf_only_query_is_classified_from_its_constraints() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    commit(&app, &ehr, &composition(ENCOUNTER)).await;

    query(
        &app,
        "SELECT DISTINCT c/name/value FROM EHR e \
         CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]",
    )
    .await;

    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(statement.categories, json!([token("Laboratory-Reports")]));
    assert_eq!(statement.basis.as_deref(), Some("queried"));
    assert_eq!(statement.evidence, json!([ENCOUNTER]));
}

/// A query that serves nothing is still classified by what it asked for.
#[tokio::test]
async fn a_zero_row_query_is_classified_from_its_constraints() {
    let (_db, pool, app, _ehr) = app(map(&json!({})), Observability::default()).await;

    query(
        &app,
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.discharge.v1]",
    )
    .await;

    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(statement.categories, json!([token("Discharge-Reports")]));
    assert_eq!(statement.basis.as_deref(), Some("queried"));
}

/// An operand under `NOT CONTAINS` is excluded content, so its category never
/// reaches the record.
#[tokio::test]
async fn a_not_contains_operand_never_counts() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    commit(&app, &ehr, &composition(ENCOUNTER)).await;

    query(
        &app,
        "SELECT COUNT(*) FROM EHR e \
         CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1] \
         NOT CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.imaging_exam_result.v0]",
    )
    .await;

    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(statement.categories, json!([token("Laboratory-Reports")]));
    assert_eq!(statement.basis.as_deref(), Some("queried"));
}

/// A FLAT write is classified by the template it was committed against.
#[tokio::test]
async fn a_flat_write_is_classified_by_its_template() {
    let templates = json!({ IPS: ["Patient-Summaries"] });
    let (_db, pool, app, ehr) = app(map(&templates), Observability::default()).await;

    let opt = openehr_its::opt14::from_xml(&ips_opt_xml()).expect("parse OPT");
    let web_template =
        openehr_sdt::flat::webtemplate::builder::build_web_template(&opt).expect("web template");
    let flat = openehr_sdt::flat::convert::composition_to_flat(&ips_composition(), &web_template)
        .expect("flatten");
    let flat_map: serde_json::Map<String, Value> = flat.into_iter().collect();
    let (status, _, text) = send(
        &app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, "application/openehr.wt.flat+json")
            .header("openehr-template-id", IPS)
            .body(Body::from(serde_json::to_string(&flat_map).unwrap()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "flat commit: {text}");

    let write = classified(&pool, "composition_create", "composition").await;
    assert_eq!(write.categories, json!([token("Patient-Summaries")]));
    assert_eq!(write.basis.as_deref(), Some("written"));
    assert_eq!(write.evidence, json!([IPS, HEALTH_SUMMARY]));
}

/// Commit a canonical composition; returns its full version uid.
async fn commit_version(app: &Router, ehr: &str, body: &Value) -> String {
    let (status, headers, text) = send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {text}");
    etag_uid(&headers)
}

/// A logical delete writes no content, so its record carries the categories of
/// the version it deleted (#3653).
#[tokio::test]
async fn a_logical_delete_is_classified_by_the_version_it_deletes() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    let uid = commit_version(&app, &ehr, &composition(ENCOUNTER)).await;
    let (status, _, text) = send(
        &app,
        Request::delete(format!("{BASE}/ehr/{ehr}/composition/{uid}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "delete: {text}");

    let delete = classified(&pool, "composition_delete", "composition").await;
    assert_eq!(delete.categories, json!([token("Laboratory-Reports")]));
    assert_eq!(delete.basis.as_deref(), Some("written"));
}

/// A `VERSIONED_COMPOSITION` read is classified by the COMPOSITION it holds
/// (#3653).
#[tokio::test]
async fn a_versioned_composition_read_is_classified_by_its_composition() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    let vo = commit(&app, &ehr, &composition(REPORT)).await;
    let (status, _, text) = send(
        &app,
        Request::get(format!("{BASE}/ehr/{ehr}/versioned_composition/{vo}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "versioned composition: {text}");

    let read = classified(&pool, "versioned_composition_get", "composition").await;
    assert_eq!(read.categories, json!([token("Medical-Imaging")]));
    assert_eq!(read.basis.as_deref(), Some("returned"));
}

/// An archetype id keeps the case it was committed with on every read path,
/// and still compares case-insensitively (BASE `base_types` master05
/// §Composite Identifiers and Case: identifiers are case-preserving through
/// persistence and case-insensitive in comparison) (#3908).
#[tokio::test]
async fn a_mixed_case_archetype_id_keeps_its_case_on_every_read_path() {
    const MIXED: &str = "openEHR-EHR-COMPOSITION.Report.v1";
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    let vo = commit(&app, &ehr, &composition(MIXED)).await;

    let (status, _, text) = send(
        &app,
        Request::get(format!("{BASE}/ehr/{ehr}/composition/{vo}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "composition read: {text}");
    let read: Value = serde_json::from_str(&text).expect("composition JSON");
    assert_eq!(
        read["archetype_node_id"],
        json!(MIXED),
        "the RM read keeps the case"
    );

    let record = classified(&pool, "composition_get", "composition").await;
    assert_eq!(
        record.categories,
        json!([token("Medical-Imaging")]),
        "the map entry in another case still classifies the composition"
    );
    assert_eq!(
        record.evidence,
        json!([MIXED]),
        "the access record keeps the case"
    );

    let (status, _, text) = send(
        &app,
        Request::post(format!("{BASE}/query/aql"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "q": "SELECT c/archetype_node_id FROM EHR e \
                          CONTAINS COMPOSITION c[openehr-ehr-composition.report.v1]"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "query: {text}");
    let result: Value = serde_json::from_str(&text).expect("result set JSON");
    assert_eq!(
        result["rows"],
        json!([[MIXED]]),
        "a predicate in another case matches, and the result keeps the stored case"
    );
    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(
        statement.evidence,
        json!([MIXED]),
        "the query record keeps the case"
    );
}

/// A CONTRIBUTION read is classified by the versions it committed, with and
/// without `Prefer: resolve_refs` (#3653).
#[tokio::test]
async fn a_contribution_read_is_classified_by_its_versions() {
    let templates = json!({ IPS: ["Patient-Summaries"] });
    let (_db, pool, app, ehr) = app(map(&templates), Observability::default()).await;
    let uid = commit_version(&app, &ehr, &ips_composition()).await;
    let vo = uid.split("::").next().unwrap().to_owned();
    let (status, _, text) = send(
        &app,
        Request::get(format!(
            "{BASE}/ehr/{ehr}/versioned_composition/{vo}/version/{uid}"
        ))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "version envelope: {text}");
    let envelope: Value = serde_json::from_str(&text).unwrap();
    let contribution = envelope["contribution"]["id"]["value"]
        .as_str()
        .expect("the version names its contribution")
        .to_owned();

    for prefer in [None, Some("return=representation, resolve_refs")] {
        let mut request = Request::get(format!("{BASE}/ehr/{ehr}/contribution/{contribution}"));
        if let Some(prefer) = prefer {
            request = request.header("prefer", prefer);
        }
        let (status, _, text) = send(&app, request.body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK, "contribution {prefer:?}: {text}");

        let read = classified(&pool, "contribution_get", "contribution").await;
        assert_eq!(
            read.categories,
            json!([token("Patient-Summaries")]),
            "{prefer:?}"
        );
        assert_eq!(read.basis.as_deref(), Some("returned"), "{prefer:?}");
        assert_eq!(read.evidence, json!([IPS, HEALTH_SUMMARY]), "{prefer:?}");
    }
}

/// An `EHR_ACCESS` holds no priority-category data, so a query over it records
/// `none`, as an `EHR_ACCESS` object read does (#3667).
#[tokio::test]
async fn an_ehr_access_query_records_none() {
    let (_db, pool, app, _ehr) = app(map(&json!({})), Observability::default()).await;

    query(&app, "SELECT a FROM EHR e CONTAINS EHR_ACCESS a").await;

    let statement = classified(&pool, "query_execute_adhoc_query_body", "query").await;
    assert_eq!(statement.categories, json!(["none"]));
    assert_eq!(statement.basis.as_deref(), Some("resource-kind"));
}

/// The wire `DV_CODED_TEXT` of the `openehr` change type `code`.
fn change_type(code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code
        }
    })
}

/// A CONTRIBUTION that deletes a COMPOSITION writes no content for it, so its
/// record carries the categories of the version it deleted, as a single
/// logical delete does (#3667).
#[tokio::test]
async fn a_contribution_delete_is_classified_by_the_version_it_deletes() {
    let (_db, pool, app, ehr) = app(map(&json!({})), Observability::default()).await;
    let uid = commit_version(&app, &ehr, &composition(REPORT)).await;
    let committer = json!({ "_type": "PARTY_IDENTIFIED", "name": "category tester" });
    let body = json!({
        "versions": [{
            "commit_audit": {
                "change_type": change_type("523", "deleted"),
                "committer": committer
            },
            "lifecycle_state": {
                "_type": "DV_CODED_TEXT",
                "value": "deleted",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "523"
                }
            },
            "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": uid }
        }],
        "audit": {
            "change_type": change_type("251", "modification"),
            "committer": committer
        }
    });
    let (status, _, text) = send(
        &app,
        Request::post(format!("{BASE}/ehr/{ehr}/contribution"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "contribution delete: {text}");

    let write = classified(&pool, "contribution_create", "contribution").await;
    assert_eq!(write.categories, json!([token("Medical-Imaging")]));
    assert_eq!(write.basis.as_deref(), Some("written"));
}

/// A tracing layer recording every span field and event field it sees.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

#[derive(Default)]
struct Fields(Vec<String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push(format!("{}={value}", field.name()));
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}={value:?}", field.name()));
    }
}

impl<S> Layer<S> for Capture
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, _id: &Id, _ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.0.lock().unwrap().extend(fields.0);
    }

    fn on_record(&self, _id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        self.0.lock().unwrap().extend(fields.0);
    }

    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().extend(fields.0);
    }
}

/// The classification is audit content: neither the template id it rests on
/// nor the category it yields appears in a span, a log event or a metric label
/// of the classified request.
#[tokio::test]
async fn the_classification_never_reaches_spans_logs_or_metrics() {
    let observability = Observability {
        management: ManagementConfig {
            enabled: true,
            endpoints: EndpointLevels {
                prometheus: AccessLevel::Public,
                ..EndpointLevels::default()
            },
            ..ManagementConfig::default()
        },
        telemetry: Some(Arc::clone(common::telemetry())),
        request_log: ferrohealth_telemetry::request_log::RequestLog::new(&[])
            .with_metrics(&common::telemetry().meter(ferroehr::telemetry::metrics::SCOPE)),
        ..Observability::default()
    };
    let templates = json!({ IPS: ["Patient-Summaries"] });
    let (_db, pool, app, ehr) = app(map(&templates), observability).await;
    let vo = commit(&app, &ehr, &ips_composition()).await;

    let capture = Capture::default();
    let lines = Arc::clone(&capture.0);
    let read = {
        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(capture));
        send(
            &app,
            Request::get(format!("{BASE}/ehr/{ehr}/composition/{vo}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
    };
    assert_eq!(read.0, StatusCode::OK, "the classified read is served");
    let record = classified(&pool, "composition_get", "composition").await;
    assert_eq!(
        record.categories,
        json!([token("Patient-Summaries")]),
        "the record itself is classified"
    );

    let lines = lines.lock().unwrap().clone();
    assert!(!lines.is_empty(), "the capture saw the request");
    for line in &lines {
        assert!(
            !line.contains(IPS) && !line.contains("Patient-Summaries"),
            "the classification leaked into telemetry: {line}"
        );
    }

    let (status, _, exposition) = send(
        &app,
        Request::get("/management/prometheus")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the exposition is served");
    assert!(!exposition.is_empty(), "the exposition carries metrics");
    for needle in [IPS, "Patient-Summaries", "health_summary"] {
        assert!(
            !exposition.contains(needle),
            "a metric label carries {needle}: {exposition}"
        );
    }
}
