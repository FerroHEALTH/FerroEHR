// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART `composition-` scopes bound the rows of an AQL query (master08
//! §Resource Scopes; #7406): a query returns only COMPOSITIONs of templates a
//! read grant covers, its `COUNT` agrees, an EHR row no contained COMPOSITION
//! decides needs a grant on every template, and a `patient/` grant stays on
//! its launch-context EHR. A query of which the scopes admit no row is refused,
//! alike for every record (#8752). The draft is silent on how a scope bounds a
//! query, so both are our own design.

use std::sync::Arc;

use axum::Router;
use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;
use http::StatusCode;

use crate::access_evaluator_patient_http::{
    AUDIENCE, EHR_OTHER, EHR_OWN, PATIENTS, SUBJECT, rest_config, seed_ehr, seed_own,
};
use crate::access_restriction_http::{MEDICS, app, commit, ehr, mark};
use crate::common;
use crate::smart_http::{config, issuer, token};
use ferroehr_rest::extensions::management::Observability;

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// The template of the IPS COMPOSITION.
const IPS: &str = "International Patient Summary";

/// The template of the eReferral COMPOSITION, an id a scope names whole: a
/// scope claim splits at spaces (RFC 6749 §3.3).
const REFERRAL: &str = "eReferral";

/// Every COMPOSITION's template, one row each.
const TEMPLATES: &str =
    "SELECT c/archetype_details/template_id/value FROM EHR e CONTAINS COMPOSITION c";

/// The number of COMPOSITIONs.
const COUNT: &str = "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c";

/// Every EHR, read with no contained object.
const EHRS: &str = "SELECT e/ehr_id/value FROM EHR e";

/// Every `EHR_STATUS`.
const STATUSES: &str = "SELECT s/uid/value FROM EHR e CONTAINS EHR_STATUS s";

/// The COMPOSITIONs of the EHR whose subject has one id.
const BY_SUBJECT: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
     WHERE e/ehr_status/subject/external_ref/id/value = 'synthetic-1'";

/// The two EHRs: the first holds two eReferrals and one IPS COMPOSITION,
/// the second one of each.
struct Seeded {
    first: String,
    second: String,
}

/// Seeds [`Seeded`] through the service, which no credential gates.
async fn seed(db: &testkit::TestDb) -> Seeded {
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()));
    let mut ehrs = Vec::new();
    for _ in 0..2 {
        let ehr = EhrId(uuid::Uuid::now_v7());
        Box::pin(svc.create_ehr_with_id_meta(ehr, WriteRequest::new(None)))
            .await
            .expect("the EHR is created");
        ehrs.push(ehr);
    }
    Box::pin(fill(&svc, ehrs[0], ehrs[1])).await;
    Seeded {
        first: ehrs[0].to_string(),
        second: ehrs[1].to_string(),
    }
}

/// Uploads both templates and commits two eReferrals and one IPS COMPOSITION
/// to `first`, and one of each to `second`.
async fn fill(svc: &FerroEhrService, first: EhrId, second: EhrId) {
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("the IPS template uploads");
    let ckm = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates/ckm");
    let opt = std::fs::read_to_string(ckm.join("ereferral.opt")).expect("the OPT is vendored");
    svc.template_adl14_upload(&opt)
        .await
        .expect("the eReferral template uploads");
    let referral: Value = serde_json::from_str(
        &std::fs::read_to_string(ckm.join("ereferral.example.json"))
            .expect("the example is vendored"),
    )
    .expect("the example is JSON");
    let ips = common::ips_canonical_composition();
    for (ehr, documents) in [
        (first, vec![&referral, &referral, &ips]),
        (second, vec![&referral, &ips]),
    ] {
        for document in documents {
            let composition =
                openehr_its::json::from_canonical_value(document).expect("the composition decodes");
            Box::pin(svc.create_composition(ehr, WriteRequest::new(composition)))
                .await
                .expect("the composition commits");
        }
    }
}

/// The status and the rows of the ad-hoc query `q` under `credential`,
/// scoped to `ehr` by the `openehr-ehr-id` header when given.
async fn run(
    app: &Router,
    credential: &str,
    q: &str,
    ehr: Option<&str>,
) -> (StatusCode, Vec<Value>) {
    let mut request = common::req("POST", format!("{BASE}/query/aql")).auth(credential);
    if let Some(ehr) = ehr {
        request = request.header("openehr-ehr-id", ehr);
    }
    rows(app, request.json(json!({ "q": q }).to_string()).build()).await
}

/// The status and the rows of `request`.
async fn rows(app: &Router, request: http::Request<axum::body::Body>) -> (StatusCode, Vec<Value>) {
    let (status, body) = common::send_json(app, request).await;
    let rows = body["rows"].as_array().cloned().unwrap_or_default();
    (status, rows)
}

/// The first cell of every row, as text, sorted.
fn firsts(rows: &[Value]) -> Vec<String> {
    let mut cells: Vec<String> = rows
        .iter()
        .map(|row| {
            row[0]
                .as_str()
                .map_or_else(|| row[0].to_string(), str::to_owned)
        })
        .collect();
    cells.sort_unstable();
    cells
}

/// The single count a `COUNT` query answers.
fn count(rows: &[Value]) -> i64 {
    rows.first()
        .and_then(|row| row[0].as_i64())
        .unwrap_or_else(|| panic!("a count row: {rows:?}"))
}

/// A `user/` token reading one template sees only its COMPOSITIONs, the
/// `COUNT` of the same query agrees, and a page holds only them.
#[tokio::test]
async fn a_user_query_returns_only_the_templates_its_read_grants_cover() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    seed(&db).await;
    let referral = token(
        &uri,
        &format!("user/aql-*.s user/composition-{REFERRAL}.r"),
        &json!({}),
    );
    let (status, found) = run(&app, &referral, TEMPLATES, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(firsts(&found), vec![REFERRAL; 3]);
    let (_, counted) = run(&app, &referral, COUNT, None).await;
    assert_eq!(count(&counted), 3);
    let (status, page) = rows(
        &app,
        common::req("POST", format!("{BASE}/query/aql"))
            .auth(&referral)
            .json(json!({ "q": TEMPLATES, "offset": 2, "fetch": 5 }).to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(firsts(&page), vec![REFERRAL], "the third and last row");

    let every = token(&uri, "user/aql-*.s user/composition-*.r", &json!({}));
    let (_, found) = run(&app, &every, TEMPLATES, None).await;
    let mut expected = [vec![REFERRAL; 3], vec![IPS; 2]].concat();
    expected.sort_unstable();
    assert_eq!(firsts(&found), expected);
    let (_, counted) = run(&app, &every, COUNT, None).await;
    assert_eq!(count(&counted), 5);
}

/// The `403` that `q` answers `credential`, scoped to `ehr` when given: its body
/// without what names the request, and the challenge.
async fn refused(app: &Router, credential: &str, q: &str, ehr: Option<&str>) -> (Value, String) {
    let mut request = common::req("POST", format!("{BASE}/query/aql")).auth(credential);
    if let Some(ehr) = ehr {
        request = request.header("openehr-ehr-id", ehr);
    }
    let request = request.json(json!({ "q": q }).to_string()).build();
    let (status, headers, body) = common::send(app, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{q}: {body}");
    let challenge = headers
        .get(http::header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut problem: Value = serde_json::from_str(&body).expect("a problem");
    if let Some(members) = problem.as_object_mut() {
        members.remove("instance");
    }
    (problem, challenge)
}

/// The detail of the problem `refused` answered.
fn detail(problem: &Value) -> &str {
    problem["detail"].as_str().unwrap_or_default()
}

/// A token with no `composition-` read grant is refused a query of COMPOSITIONs
/// and their `COUNT`, whatever other permissions its `composition-` grants hold:
/// an answer with no rows would read as a record that holds nothing. The refusal
/// names the scope that is missing.
#[tokio::test]
async fn a_query_without_a_composition_read_grant_is_refused() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    seed(&db).await;
    for scope in ["user/aql-*.s", "user/aql-*.s user/composition-*.cu"] {
        let credential = token(&uri, scope, &json!({}));
        for q in [TEMPLATES, COUNT, EHRS] {
            let (problem, challenge) = refused(&app, &credential, q, None).await;
            assert!(
                detail(&problem).contains("needs a `composition-` scope with read permission"),
                "{scope}: {q}: {problem}"
            );
            assert!(
                challenge.contains("insufficient_scope"),
                "{scope}: {q}: {challenge}"
            );
        }
    }
}

/// The refusal tells nothing of the record: an EHR with content, one whose
/// COMPOSITION the person keeps back, one kept back as a whole, one that was
/// erased and one that is not there answer it word for word.
#[tokio::test]
async fn the_refusal_of_a_query_is_the_same_for_every_record() {
    let (_db, pool, app) = app().await;
    let (plain, part, whole) = (ehr(&app).await, ehr(&app).await, ehr(&app).await);
    let gone = ehr(&app).await;
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .admin_ehr_delete(gone.parse().expect("an EHR id"))
        .await
        .expect("the EHR is erased");
    commit(&app, &plain).await;
    let kept = commit(&app, &part).await;
    commit(&app, &whole).await;
    mark(&app, &part, Some(&kept), false).await;
    mark(&app, &whole, None, false).await;
    let unknown = uuid::Uuid::now_v7().to_string();
    for (scope, q) in [
        ("user/aql-*.s", TEMPLATES),
        ("user/aql-*.s", COUNT),
        ("user/aql-*.s user/composition-eReferral.r", STATUSES),
        ("user/aql-*.s user/composition-eReferral.r", BY_SUBJECT),
    ] {
        let credential = common::bearer(&json!({
            "sub": "medic", "iss": MEDICS, "aud": "ferroehr",
            "exp": jiff::Timestamp::now().as_second() + 3600,
            "roles": ["USER"], "scope": scope,
        }));
        let expected = refused(&app, &credential, q, Some(&plain)).await;
        assert!(
            detail(&expected.0).contains("scope"),
            "{scope}: {}",
            expected.0
        );
        for (case, named) in [
            ("a COMPOSITION kept back", &part),
            ("an EHR kept back", &whole),
            ("an EHR that was erased", &gone),
            ("an EHR that is not there", &unknown),
        ] {
            let answer = refused(&app, &credential, q, Some(named)).await;
            assert_eq!(answer, expected, "{case}: {scope}: {q}");
        }
    }
}

/// The EHR's own data, an `EHR` row no contained COMPOSITION decides and an
/// `EHR_STATUS`, needs a read grant on every template, as its routes do.
#[tokio::test]
async fn the_ehr_s_own_data_needs_a_read_grant_on_every_template() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    let seeded = seed(&db).await;
    let referral = token(
        &uri,
        &format!("user/aql-*.s user/composition-{REFERRAL}.r"),
        &json!({}),
    );
    for q in [EHRS, STATUSES] {
        let (problem, _) = refused(&app, &referral, q, None).await;
        assert!(
            detail(&problem).contains("needs a `composition-*` scope with read permission"),
            "{q}: {problem}"
        );
    }
    let every = token(&uri, "user/aql-*.s user/composition-**.r", &json!({}));
    let (_, found) = run(&app, &every, EHRS, None).await;
    let mut seeded = vec![seeded.first, seeded.second];
    seeded.sort_unstable();
    assert_eq!(firsts(&found), seeded);
    let (_, found) = run(&app, &every, STATUSES, None).await;
    assert_eq!(found.len(), 2);
    let linked = "SELECT e/ehr_id/value FROM EHR e CONTAINS COMPOSITION c";
    let (_, found) = run(&app, &referral, linked, None).await;
    assert_eq!(found.len(), 3, "an EHR row a contained COMPOSITION decides");
    let either = "SELECT e/ehr_id/value FROM EHR e \
                  CONTAINS (COMPOSITION c[openEHR-EHR-COMPOSITION.referral.v1] \
                  OR COMPOSITION d[openEHR-EHR-COMPOSITION.health_summary.v1])";
    let (status, found) = run(&app, &referral, either, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found.len(), 2, "each EHR holds an eReferral");
}

/// A path into the `EHR_STATUS` of an `EHR` needs the read grant the `EHR_STATUS`
/// itself needs, in every clause, and a template the grants do not cover is
/// refused by name; what the grants may answer is served without the rest.
#[tokio::test]
async fn a_path_of_the_ehr_status_needs_a_read_grant_on_every_template() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    seed(&db).await;
    let covered = |pattern: &str| {
        let scope = format!("user/aql-*.s user/composition-{pattern}.r");
        token(&uri, &scope, &json!({}))
    };
    let (referral, every) = (covered(REFERRAL), covered("*"));
    let queryable = "SELECT e/ehr_status/is_queryable, c/uid/value \
                     FROM EHR e CONTAINS COMPOSITION c";
    let only_queryable = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                          WHERE e/ehr_status/is_queryable = true";
    let subject = "SELECT CONCAT(e/ehr_status/subject/external_ref/id/value, '') \
                   FROM EHR e CONTAINS COMPOSITION c";
    for q in [queryable, only_queryable, BY_SUBJECT, subject] {
        let (problem, _) = refused(&app, &referral, q, None).await;
        assert!(
            detail(&problem).contains("needs a `composition-*` scope with read permission"),
            "{q}: {problem}"
        );
        let (status, _) = run(&app, &every, q, None).await;
        assert_eq!(status, StatusCode::OK, "{q}");
    }
    let summaries = format!("{TEMPLATES} WHERE c/archetype_details/template_id/value = '{IPS}'");
    let (problem, _) = refused(&app, &referral, &summaries, None).await;
    assert!(detail(&problem).contains("for that template"), "{problem}");
    let (_, found) = run(&app, &every, &summaries, None).await;
    assert_eq!(found.len(), 2);

    let either = "SELECT c/uid/value, s/uid/value \
                  FROM EHR e CONTAINS (COMPOSITION c OR EHR_STATUS s)";
    let (status, found) = run(&app, &referral, either, None).await;
    assert_eq!(status, StatusCode::OK);
    let mut compositions: Vec<&str> = found.iter().filter_map(|row| row[0].as_str()).collect();
    compositions.sort_unstable();
    compositions.dedup();
    assert_eq!(compositions.len(), 3, "each eReferral: {found:?}");
    assert!(
        found.iter().all(|row| row[1].is_null()),
        "no EHR_STATUS: {found:?}"
    );
}

/// A pattern covers templates by the scope grammar: `*` within one `::`
/// segment, `**` and a bare `*` everything, and a pattern with no wildcard
/// one template id exactly, case kept (master08 §Resource Scopes).
#[tokio::test]
async fn template_patterns_follow_the_scope_grammar() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    seed(&db).await;
    for (pattern, expected) in [
        ("International*", 2),
        ("Intern*Summary", 2),
        ("eRef*", 3),
        ("eReferral", 3),
        ("ereferral", 0),
        ("eReferral.v1", 0),
        ("**l", 3),
        ("**", 5),
        ("*", 5),
    ] {
        let credential = token(
            &uri,
            &format!("user/aql-*.s user/composition-{pattern}.r"),
            &json!({}),
        );
        let (status, counted) = run(&app, &credential, COUNT, None).await;
        assert_eq!(status, StatusCode::OK, "{pattern}");
        assert_eq!(count(&counted), expected, "{pattern}");
    }
    let both = token(
        &uri,
        "user/aql-*.s user/composition-eReferral.r user/composition-International*.rs",
        &json!({}),
    );
    let (_, counted) = run(&app, &both, COUNT, None).await;
    assert_eq!(count(&counted), 5, "two read grants add up");
}

/// A `patient/` token stays on its launch-context EHR, and its
/// `composition-` read grants bound the rows it reads there.
#[tokio::test]
async fn a_patient_query_stays_on_its_ehr_and_within_its_templates() {
    let (_pg, pool) = common::migrated_pool().await;
    let svc = Arc::new(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ));
    let seeder = common::build_with(common::api_config(false), Arc::clone(&svc)).await;
    seed_own(&seeder, &pool).await;
    seed_ehr(&seeder, EHR_OTHER).await;
    let own: EhrId = EHR_OWN.parse().expect("an EHR id");
    Box::pin(fill(&svc, own, EHR_OTHER.parse().expect("an EHR id"))).await;
    let app = common::build_full(rest_config(), svc, None, Observability::default()).await;
    let patient = |scope: &str| {
        common::bearer(&json!({
            "sub": SUBJECT, "iss": PATIENTS, "aud": AUDIENCE,
            "exp": jiff::Timestamp::now().as_second() + 3600,
            "scope": scope,
            "ehrId": EHR_OWN,
        }))
    };
    let referral = patient(&format!("patient/aql-*.s patient/composition-{REFERRAL}.r"));
    let (status, found) = run(&app, &referral, TEMPLATES, Some(EHR_OWN)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(firsts(&found), vec![REFERRAL; 2]);
    let (status, _) = run(&app, &referral, TEMPLATES, Some(EHR_OTHER)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "another EHR");
    let (status, _) = run(&app, &referral, TEMPLATES, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a query naming no EHR");
    let every = patient("patient/aql-*.s patient/composition-*.r");
    let (_, found) = run(&app, &every, TEMPLATES, Some(EHR_OWN)).await;
    let mut expected = vec![REFERRAL, REFERRAL, IPS];
    expected.sort_unstable();
    assert_eq!(firsts(&found), expected);
}

/// A `system/` token is bounded by its `composition-` read grants as a
/// `user/` token is, here through the stored query its `aql-` grant names.
#[tokio::test]
async fn a_system_query_is_bounded_by_its_composition_read_grants() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    seed(&db).await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()));
    let name = "org.example::templates";
    svc.query_store(
        &name.parse().expect("a qualified query name"),
        None,
        "AQL",
        TEMPLATES.to_owned(),
    )
    .await
    .expect("the query is stored");
    let stored = |credential: &str| {
        common::req("GET", format!("{BASE}/query/{name}"))
            .accept("application/json")
            .auth(credential)
            .build()
    };
    let referral = token(
        &uri,
        &format!("system/aql-{name}.s system/composition-{REFERRAL}.r"),
        &json!({}),
    );
    let (status, found) = rows(&app, stored(&referral)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(firsts(&found), vec![REFERRAL; 3]);
    let none = token(&uri, &format!("system/aql-{name}.s"), &json!({}));
    let (status, body) = common::send_json(&app, stored(&none)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

/// The answer of the ad-hoc query `q` naming `ehr` under `credential`: its status and what it
/// tells of the whole record.
async fn told(
    app: &Router,
    credential: &str,
    method: &str,
    uri: &str,
    q: Option<&str>,
) -> (StatusCode, Option<String>, String) {
    let request = common::req(method, format!("{BASE}{uri}")).auth(credential);
    let request = match q {
        Some(q) => request.json(json!({ "q": q }).to_string()),
        None => request,
    };
    let (status, headers, body) = common::send(app, request.build()).await;
    let notices = headers.get("ferroehr-notices");
    let notices = notices.map(|value| value.to_str().expect("text").to_owned());
    (status, notices, body)
}

/// Archives both EHRs on 20 December 2026.
async fn archive(db: &testkit::TestDb) {
    sqlx::query("UPDATE clinical.ehr SET archived_at = '2026-12-20T08:30:00Z'")
        .execute(&db.pool())
        .await
        .expect("the records are marked archived");
}

/// A token that reads the COMPOSITIONs of one template is told what holds of the record its
/// query names, though `GET /ehr/{ehr_id}` needs a read grant on every template: it is shown
/// documents of that record and has no other way to hear it (#8896).
#[tokio::test]
async fn a_query_tells_a_token_that_reads_one_template() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    let seeded = seed(&db).await;
    archive(&db).await;
    let scope = format!("user/aql-*.s user/composition-{REFERRAL}.rs");
    let credential = token(&uri, &scope, &json!({}));
    let (status, notices, body) = told(
        &app,
        &credential,
        "POST",
        &format!("/query/aql?ehr_id={}", seeded.first),
        Some(TEMPLATES),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(notices.as_deref(), Some("archived=2026-12-20T08:30:00Z"));
    let record = format!("/ehr/{}", seeded.first);
    let (status, notices, body) = told(&app, &credential, "GET", &record, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(notices, None, "{body}");
}

/// A token that reads no COMPOSITION is refused the query and told nothing of the record
/// (#8896).
#[tokio::test]
async fn a_query_tells_a_token_that_reads_no_template_nothing() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    let seeded = seed(&db).await;
    archive(&db).await;
    let credential = token(&uri, "user/aql-*.s", &json!({}));
    let named = format!("/query/aql?ehr_id={}", seeded.first);
    for q in [TEMPLATES, COUNT, EHRS] {
        let (status, notices, body) = told(&app, &credential, "POST", &named, Some(q)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{q}: {body}");
        assert_eq!(notices, None, "{q}: {body}");
    }
}
