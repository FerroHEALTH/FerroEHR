// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end tests of the RESTful-ATNA **ITI-81 Retrieve ATNA Audit Event**
//! surface (`GET /fhir/r4/AuditEvent`) over the real axum app + real
//! `FerroEhrService` + real `PostgreSQL` 18: the searchset Bundle over the
//! local Audit Record Repository, the supported filter subset, the
//! store-disabled `404`, and the RBAC admin gate (the node's security log is
//! an operator surface). No openEHR spec governs this — the retrieval
//! semantics are IHE's (`RESTful` ATNA supplement, ITI-81).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::party_binding::grants::operation::{GrantCeiling, Operation};
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::render::RenderPolicy;
use ferroehr::system_log::store::AuditStore;
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use http::{Request, StatusCode};
use jiff::Timestamp;
use serde_json::Value;
use tower::ServiceExt;

use crate::common;

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// A date window around every seeded record: ITI-81 requires at least one
/// `date` parameter (`RESTful` ATNA §3.81.4.1.2.1).
pub(super) const WINDOW: &str = "date=ge2026-07-01";

fn rest_config() -> AppConfig {
    let mut config = AppConfig {
        server: common::server(),
        ..AppConfig::default()
    };
    common::basic_users(&mut config, USERS);
    config
}

/// The Basic users: an administrator, a clinician and a portal holding the
/// subject-scoped audit role.
const USERS: &[(&str, &[&str])] = &[
    ("root", &["ADMIN"]),
    ("user", &["USER"]),
    ("portal", &["PORTAL"]),
];

fn authz(enabled: bool) -> Option<Arc<AuthzHandle>> {
    let mut cfg = AuthzConfig::default();
    cfg.rbac.enabled = enabled;
    AuthzHandle::build(&cfg, &rest_config().api.base_path).map(Arc::new)
}

pub(super) fn basic(name: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{name}:pw").as_bytes())
    )
}

/// The render policy the seeded records are written under.
fn policy() -> RenderPolicy {
    RenderPolicy {
        source_id: "ferroehr".to_owned(),
        enterprise_site_id: "site-1".to_owned(),
        server_host: "10.42.23.77".to_owned(),
        value_if_missing: "UNKNOWN".to_owned(),
        ..RenderPolicy::default()
    }
}

/// Seed one stored audit record directly through the store (the drain's
/// write path, minus the queue).
pub(super) async fn seed(
    store: &AuditStore,
    at: &str,
    action: EventActionCode,
    principal: &str,
    patient: Option<&str>,
) {
    let mut e = AuditEvent::new(action, ObjectClass::Composition, EventOutcome::Success);
    principal.clone_into(&mut e.user_id);
    e.object_id = Some("8fa1::ferroehr::1".to_owned());
    e.event_type = Some(EventType::rest("composition_get"));
    e.timestamp = at.parse::<Timestamp>().expect("ts");
    store.insert(&e, patient).await.expect("seed");
}

/// The app + store over a fresh DB; `with_store` controls the ITI-81 gate.
pub(super) async fn app(with_store: bool, rbac: bool) -> (testkit::TestDb, Router, AuditStore) {
    let (pg, pool) = common::migrated_pool().await;
    let store = AuditStore::new(pool.clone()).with_render_policy(policy());
    let mut svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_binding_mapping(crate::party_binding_http::mapping())
        .with_grant_ceiling(GrantCeiling::new([Operation::ReadSubjectAudit]));
    if with_store {
        svc = svc.with_audit_store(store.clone());
    }
    common::grant_basic_users(&svc, &pool, USERS).await;
    common::grant_to(&svc, &pool, "portal", Operation::ReadSubjectAudit).await;
    let app = common::build_full(
        rest_config(),
        Arc::new(svc),
        authz(rbac),
        ferroehr_rest::extensions::management::Observability::default(),
    )
    .await;
    (pg, app, store)
}

pub(super) fn get(path: &str, auth: &str) -> Request<Body> {
    common::req("GET", common::full(path)).auth(auth).build()
}

pub(super) async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

/// The ITI-81 retrieval is a FHIR interface, served at the FHIR root beside the
/// openEHR base path and never under it: ITS-REST defines no FHIR route
/// (#4330).
#[tokio::test]
async fn the_retrieval_is_served_at_the_fhir_root_only() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    let served = app
        .clone()
        .oneshot(get("/fhir/r4/AuditEvent?date=ge2026-07-01", &basic("root")))
        .await
        .expect("response");
    assert_eq!(served.status(), StatusCode::OK);
    for old in [
        format!("{BASE}/fhir/r4/AuditEvent?date=ge2026-07-01"),
        format!("{BASE}/terminology"),
        format!("{BASE}/admin/config"),
    ] {
        let gone = app
            .clone()
            .oneshot(common::req("GET", &old).auth(basic("root")).build())
            .await
            .expect("response");
        assert_eq!(gone.status(), StatusCode::NOT_FOUND, "{old}");
    }
}

#[tokio::test]
async fn searchset_bundle_with_filters_and_paging() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    seed(
        &store,
        "2026-07-12T09:00:00Z",
        EventActionCode::Create,
        "bob",
        Some("patient-2"),
    )
    .await;
    seed(
        &store,
        "2026-07-14T10:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;

    // Within the window and otherwise unfiltered: all three, newest first.
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&_total=accurate"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get("content-type").unwrap(),
        "application/fhir+json"
    );
    let bundle = body_json(resp).await;
    assert_eq!(bundle["resourceType"], "Bundle");
    assert_eq!(bundle["type"], "searchset");
    assert_eq!(bundle["total"], 3);
    assert_eq!(bundle["entry"][0]["resource"]["resourceType"], "AuditEvent");

    // patient + agent filters.
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&patient=patient-1&agent=alice&_total=accurate"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 2);

    // date range narrows to the middle record.
    let resp = app
        .clone()
        .oneshot(get(
            "/fhir/r4/AuditEvent?date=ge2026-07-11T00:00:00Z&date=le2026-07-13T00:00:00Z&_total=accurate",
            &basic("root"),
        ))
        .await
        .expect("resp");
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 1);
    assert_eq!(bundle["entry"][0]["resource"]["action"], "C");

    // action filter + paging.
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&action=R&_count=1&_offset=1&_total=accurate"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 2, "total counts all matches");
    assert_eq!(
        bundle["entry"].as_array().map(Vec::len),
        Some(1),
        "one page entry"
    );

    assert_eq!(
        bundle["link"].as_array().map(Vec::len),
        Some(1),
        "the last page names no next page: {bundle}"
    );
}

/// The query grammar of `ihe-atna`: a day without a prefix is `eq`, a
/// malformed value is `invalid`, and a query without a `date` is refused.
#[tokio::test]
async fn the_date_grammar_and_the_required_date() {
    let (_pg, app, store) = app(true, false).await;
    seed(
        &store,
        "2026-07-12T09:00:00Z",
        EventActionCode::Create,
        "bob",
        Some("patient-2"),
    )
    .await;

    // A page with more behind it names the next one.
    seed(
        &store,
        "2026-07-12T10:00:00Z",
        EventActionCode::Create,
        "bob",
        Some("patient-2"),
    )
    .await;
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&_count=1"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    let bundle = body_json(resp).await;
    assert_eq!(bundle["link"][1]["relation"], "next", "{bundle}");
    assert_eq!(
        bundle["link"][1]["url"],
        format!("AuditEvent?{WINDOW}&_count=1&_offset=1"),
        "{bundle}"
    );

    // A day with no prefix is `eq` (FHIR R4 Search §3.1.1.4.5): the whole day.
    let resp = app
        .clone()
        .oneshot(get(
            "/fhir/r4/AuditEvent?date=2026-07-12&_total=accurate",
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["total"], 2);

    // An instant finer than the microsecond the store keeps still finds its
    // record, as the viewer's record page asks for it by its `recorded`.
    seed(
        &store,
        "2026-07-15T10:00:00.5713589Z",
        EventActionCode::Read,
        "carol",
        Some("patient-3"),
    )
    .await;
    let resp = app
        .clone()
        .oneshot(get(
            "/fhir/r4/AuditEvent?date=le2026-07-15T10:00:00.5713589Z&patient=patient-3&_total=accurate",
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["total"], 1);

    // A malformed supported parameter is a 400 OperationOutcome.
    let resp = app
        .clone()
        .oneshot(get("/fhir/r4/AuditEvent?date=ge2026-13-01", &basic("root")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let outcome = body_json(resp).await;
    assert_eq!(outcome["resourceType"], "OperationOutcome");
    assert_eq!(outcome["issue"][0]["code"], "invalid");

    // `RESTful` ATNA §3.81.4.1.2.1: at least one `date` parameter shall be
    // present, and §3.81.4.2.2 lets the repository answer its absence 400.
    let resp = app
        .clone()
        .oneshot(get("/fhir/r4/AuditEvent?patient=patient-1", &basic("root")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let outcome = body_json(resp).await;
    assert_eq!(outcome["issue"][0]["code"], "invalid");
}

#[tokio::test]
async fn disabled_store_answers_404() {
    let (_pg, app, _store) = app(false, false).await;
    let resp = app
        .oneshot(get("/fhir/r4/AuditEvent", &basic("root")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let outcome = body_json(resp).await;
    assert_eq!(outcome["resourceType"], "OperationOutcome");
}

/// Authentication runs before the group's own gate, so an anonymous caller is
/// answered `401` and never learns that the group is disabled (ITS-REST
/// `Requests_and_responses.md` §Authentication and authorization).
#[tokio::test]
async fn a_disabled_store_answers_an_anonymous_caller_401() {
    let (_pg, app, _store) = app(false, false).await;
    let anonymous = common::req("GET", common::full("/fhir/r4/AuditEvent")).build();
    let resp = app.oneshot(anonymous).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rbac_gates_the_audit_surface_to_admins() {
    let (_pg, app, store) = app(true, true).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;

    // A plain USER is forbidden (the audit trail is an operator surface).
    let resp = app
        .clone()
        .oneshot(get("/fhir/r4/AuditEvent", &basic("user")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // An ADMIN retrieves.
    let resp = app
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&_total=accurate"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 1);
}

/// The subject-scoped grant (#3240, #5521): a caller holding a
/// `read_subject_audit` grant in the CDR reads the access log for the one
/// subject it names and nothing else — the grant a patient portal holds
/// instead of an admin credential over every patient's log (GDPR Art. 15
/// with Recital 63, EHDS Art. 9).
#[tokio::test]
async fn a_subject_audit_grant_reads_one_subjects_log_and_nothing_else() {
    let (_pg, app, store) = app(true, true).await;
    seed(
        &store,
        "2026-07-10T08:00:00Z",
        EventActionCode::Read,
        "alice",
        Some("patient-1"),
    )
    .await;
    seed(
        &store,
        "2026-07-10T08:01:00Z",
        EventActionCode::Read,
        "bob",
        Some("patient-2"),
    )
    .await;

    // Scoped to one subject: the portal reads that subject's records only.
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&patient=patient-1&_total=accurate"),
            &basic("portal"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 1, "{bundle}");
    assert!(
        bundle["entry"][0]["resource"]["agent"]
            .as_array()
            .expect("agents")
            .iter()
            .any(|agent| agent["requestor"] == true
                && agent["who"]["identifier"]["value"] == "alice"),
        "{bundle}"
    );

    // Unscoped: the same grant is refused, with the reason naming the parameter.
    let resp = app
        .clone()
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}"),
            &basic("portal"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let outcome = body_json(resp).await;
    assert!(
        outcome["issue"][0]["diagnostics"]
            .as_str()
            .is_some_and(|d| d.contains("`patient` parameter is required")),
        "{outcome}"
    );

    // A caller with neither the admin role nor the grant is still refused, even
    // when it names a patient.
    let resp = app
        .clone()
        .oneshot(get("/fhir/r4/AuditEvent?patient=patient-1", &basic("user")))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // The admin keeps the unscoped retrieval.
    let resp = app
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&_total=accurate"),
            &basic("root"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["total"], 2);
}

/// Seeds the two records the shall-parameter test tells apart.
async fn seed_two(store: &AuditStore) {
    let records = [
        (
            "2026-07-10T08:00:00Z",
            EventActionCode::Read,
            EventOutcome::Success,
            "alice",
            "patient-1",
            "10.1.2.3",
            "8fa1::ferroehr::1",
            "composition_get",
        ),
        (
            "2026-07-12T09:00:00Z",
            EventActionCode::Create,
            EventOutcome::MinorFailure,
            "bob",
            "patient-2",
            "192.168.7.9",
            "9bb2::ferroehr::1",
            "composition_create",
        ),
    ];
    for (at, action, outcome, principal, patient, address, object, operation) in records {
        let mut e = AuditEvent::new(action, ObjectClass::Composition, outcome);
        principal.clone_into(&mut e.user_id);
        e.client_ip = Some(address.to_owned());
        e.object_id = Some(object.to_owned());
        e.event_type = Some(EventType::rest(operation));
        e.timestamp = at.parse::<Timestamp>().expect("ts");
        store.insert(&e, Some(patient)).await.expect("seed");
    }
}

/// Every search parameter `RESTful` ATNA §3.81.4.1.2.2 says the repository
/// shall support matches what it names and nothing else: OR within one
/// parameter, AND across parameters, and the three token forms of FHIR R4
/// Search §3.1.1.4.10 (a value recorded without a system matches `code` and
/// `|code`, and a query naming another system matches nothing).
#[tokio::test]
async fn every_shall_parameter_matches_what_it_names() {
    let (_pg, app, store) = app(true, false).await;
    seed_two(&store).await;
    let entity_type = "http://terminology.hl7.org/CodeSystem/audit-entity-type";
    let object_role = "http://terminology.hl7.org/CodeSystem/object-role";
    let event_type = "http://terminology.hl7.org/CodeSystem/audit-event-type";
    let operation = "urn:openehr:its-rest:operation";
    let cases: Vec<(String, Vec<&str>)> = vec![
        ("address=10.1.2".to_owned(), vec!["R"]),
        ("address=192.168".to_owned(), vec!["C"]),
        ("address=10.1.2,192.168".to_owned(), vec!["R", "C"]),
        ("address=172.16".to_owned(), vec![]),
        ("agent.identifier=alice".to_owned(), vec!["R"]),
        ("agent.identifier=%7Calice".to_owned(), vec!["R"]),
        ("agent.identifier=urn:x%7Calice".to_owned(), vec![]),
        ("agent.identifier=alice,bob".to_owned(), vec!["R", "C"]),
        ("patient.identifier=patient-1".to_owned(), vec!["R"]),
        ("patient.identifier=%7Cpatient-2".to_owned(), vec!["C"]),
        ("patient.identifier=urn:x%7Cpatient-1".to_owned(), vec![]),
        ("entity.identifier=8fa1::ferroehr::1".to_owned(), vec!["R"]),
        ("entity.identifier=patient-2".to_owned(), vec!["C"]),
        ("entity.identifier=patient-3".to_owned(), vec![]),
        (format!("entity-type={entity_type}%7C1"), vec!["R", "C"]),
        (format!("entity-type={entity_type}%7C"), vec!["R", "C"]),
        ("entity-type=%7C1".to_owned(), vec![]),
        ("entity-type=9".to_owned(), vec![]),
        (format!("entity-role={object_role}%7C1"), vec!["R", "C"]),
        ("entity-role=urn:x%7C1".to_owned(), vec![]),
        ("type=rest".to_owned(), vec!["R", "C"]),
        (format!("type={event_type}%7Crest"), vec!["R", "C"]),
        ("type=urn:x%7Crest".to_owned(), vec![]),
        ("subtype=composition_get".to_owned(), vec!["R"]),
        (
            format!("subtype={operation}%7Ccomposition_create"),
            vec!["C"],
        ),
        (
            "subtype=composition_get,composition_create".to_owned(),
            vec!["R", "C"],
        ),
        ("subtype=composition_delete".to_owned(), vec![]),
        ("outcome=0".to_owned(), vec!["R"]),
        ("outcome=4".to_owned(), vec!["C"]),
        ("outcome=0,4".to_owned(), vec!["R", "C"]),
        ("action=R,C".to_owned(), vec!["R", "C"]),
        ("patient=patient-1,patient-2".to_owned(), vec!["R", "C"]),
        ("patient=patient-1&agent=bob".to_owned(), vec![]),
        (
            "subtype=composition_get&subtype=composition_create".to_owned(),
            vec![],
        ),
        ("source.identifier=ferroehr".to_owned(), vec!["R", "C"]),
        ("source.identifier=urn:x%7Cferroehr".to_owned(), vec![]),
    ];
    for (criteria, expected) in cases {
        let resp = app
            .clone()
            .oneshot(get(
                &format!("/fhir/r4/AuditEvent?{WINDOW}&{criteria}"),
                &basic("root"),
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::OK, "{criteria}");
        let bundle = body_json(resp).await;
        let mut actions: Vec<String> = bundle["entry"].as_array().map_or_default(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry["resource"]["action"].as_str().map(str::to_owned))
                .collect()
        });
        actions.sort_unstable();
        let mut expected: Vec<String> = expected.iter().map(|a| (*a).to_owned()).collect();
        expected.sort_unstable();
        assert_eq!(actions, expected, "{criteria}: {bundle}");
    }
}

/// The subject-scoped grant stays held to one subject: two patients, in one
/// parameter or two, are refused, and `patient.identifier` scopes the read as
/// `patient` does.
#[tokio::test]
async fn a_subject_audit_grant_cannot_name_two_subjects() {
    let (_pg, app, store) = app(true, true).await;
    seed_two(&store).await;
    for criteria in [
        "patient=patient-1,patient-2",
        "patient=patient-1&patient=patient-2",
        "patient=patient-1&patient.identifier=patient-2",
        "patient.identifier=urn:x%7Cpatient-1",
    ] {
        let resp = app
            .clone()
            .oneshot(get(
                &format!("/fhir/r4/AuditEvent?{WINDOW}&{criteria}"),
                &basic("portal"),
            ))
            .await
            .expect("resp");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{criteria}");
    }
    let resp = app
        .oneshot(get(
            &format!("/fhir/r4/AuditEvent?{WINDOW}&patient.identifier=patient-2&_total=accurate"),
            &basic("portal"),
        ))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let bundle = body_json(resp).await;
    assert_eq!(bundle["total"], 1, "{bundle}");
    assert_eq!(bundle["entry"][0]["resource"]["action"], "C", "{bundle}");
}

/// The page is served without its total unless `_total` asks for one (FHIR R4
/// Search §3.1.1.5.2), the `next` link still says whether another page
/// follows, and a `_total` outside the three values is refused (#5702).
#[tokio::test]
async fn the_total_is_counted_only_when_asked() {
    let (_pg, app, store) = app(true, false).await;
    for at in [
        "2026-07-12T09:00:00Z",
        "2026-07-12T10:00:00Z",
        "2026-07-12T11:00:00Z",
    ] {
        seed(&store, at, EventActionCode::Read, "bob", Some("patient-2")).await;
    }
    let read = |query: String| {
        let app = app.clone();
        async move {
            let resp = app
                .oneshot(get(&format!("/fhir/r4/AuditEvent?{query}"), &basic("root")))
                .await
                .expect("resp");
            let status = resp.status();
            (status, body_json(resp).await)
        }
    };
    for (query, total) in [
        (format!("{WINDOW}&_count=2"), None),
        (format!("{WINDOW}&_count=2&_total=none"), None),
        (format!("{WINDOW}&_count=2&_total=accurate"), Some(3)),
        (format!("{WINDOW}&_count=2&_total=estimate"), Some(3)),
    ] {
        let (status, bundle) = read(query.clone()).await;
        assert_eq!(status, StatusCode::OK, "{query}: {bundle}");
        match total {
            Some(total) => assert_eq!(bundle["total"], total, "{query}: {bundle}"),
            None => assert!(bundle.get("total").is_none(), "{query}: {bundle}"),
        }
        assert_eq!(bundle["entry"].as_array().map(Vec::len), Some(2), "{query}");
        assert_eq!(bundle["link"][1]["relation"], "next", "{query}: {bundle}");
    }
    // The last page names no next page, counted or not.
    for query in [
        format!("{WINDOW}&_count=2&_offset=2"),
        format!("{WINDOW}&_count=2&_offset=2&_total=accurate"),
    ] {
        let (_, bundle) = read(query.clone()).await;
        assert_eq!(bundle["entry"].as_array().map(Vec::len), Some(1), "{query}");
        assert_eq!(
            bundle["link"].as_array().map(Vec::len),
            Some(1),
            "{query}: {bundle}"
        );
    }
    // A full last page has no record behind it, so it names no next page.
    let (_, bundle) = read(format!("{WINDOW}&_count=3")).await;
    assert_eq!(bundle["link"].as_array().map(Vec::len), Some(1), "{bundle}");
    // `_count=0` asks for the total alone.
    let (_, bundle) = read(format!("{WINDOW}&_count=0")).await;
    assert_eq!(bundle["total"], 3, "{bundle}");
    let (status, bundle) = read(format!("{WINDOW}&_total=all")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bundle}");
}
