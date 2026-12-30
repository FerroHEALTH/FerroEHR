// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a record's person and their representative learn of anybody else, and
//! what they change for anybody else: nothing, whatever scope their token
//! carries. Their tokens hold the full `user/` grants; that of an app launched
//! for one patient holds `patient/` grants alone.
//!
//! A cohort query is about others, so a caller confined to one record is
//! refused it. An EHR Extract export that names a subject answers for another
//! person's record as for none, as `GET /ehr?subject_id=` does (#6106). The
//! stored queries, the templates and the archetypes are shared by every user, so
//! neither of the two writes one; ITS-REST overview §"HTTP status codes" gives
//! the `403` of a request the service "refuses to authorize". No openEHR spec
//! governs who a person is, the cohort query or the export route: our own design.

use std::sync::Arc;

use axum::Router;
use ferroehr::party_binding::source::BindingSource;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::linkage::cohort::config::CohortConfig;
use ferrohealth_smart::party::source::{Lookup, PartyRecord, PartySource, Query, SourceError};
use ferrohealth_smart::party::{Markers, PartyRef, PartyState};
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};

use crate::common;
use crate::own_person_http::{PERSON, Patient, rbac_router};
use crate::party_binding_http::{LOGIN, mapping, token};
use crate::representation_http::{
    Family, Recorded, STRANGER, ehr, family, representative, router, stored,
};

/// A `PERSON` no EHR names.
pub(crate) const NOBODY: &str = "9c3d4e5f-6a7b-4c8d-8e9f-1a2b3c4d5e6f";

/// The `PERSON` the EHR of [`launched`] is about.
const LAUNCHED: &str = "2e4f6a8b-1c3d-4e5f-8a9b-0c1d2e3f4a5b";

/// A service over a fresh database that serves a cohort of named subjects and
/// suppresses nothing.
async fn service() -> (testkit::TestDb, Arc<FerroEhrService>) {
    let (db, pool) = common::migrated_pool().await;
    common::open_key_spaces(&pool, &[LOGIN]).await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_binding_mapping(mapping())
        .with_ehr_index(EhrIndexProvider::Local)
        .with_cohort(CohortConfig {
            small_cell_threshold: 0,
            subjects: true,
            ..CohortConfig::default()
        });
    (db, Arc::new(svc))
}

/// A caller confined to one record: the app that binds them, their token, their
/// record and the `PERSON` it is about.
struct Confined {
    _db: testkit::TestDb,
    svc: Arc<FerroEhrService>,
    app: Router,
    credential: String,
    own: String,
    subject: String,
    refusal: &'static str,
}

/// The person themself, beside a stranger who has an EHR.
async fn person() -> Confined {
    let (db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    ehr(&svc, Some(STRANGER)).await;
    let app = router(Arc::clone(&svc), Arc::new(Patient)).await;
    Confined {
        _db: db,
        svc,
        app,
        credential: token("eva-login", &json!({})),
        own,
        subject: PERSON.to_owned(),
        refusal: "refused-not-subject",
    }
}

/// The representative of a child, beside a stranger who has an EHR.
async fn parent() -> Confined {
    let (db, svc) = service().await;
    let family: Family = family(&svc).await;
    stored(&svc, &family).await;
    ehr(&svc, Some(STRANGER)).await;
    let app = router(Arc::clone(&svc), Arc::new(Recorded::of(&family))).await;
    Confined {
        _db: db,
        svc,
        app,
        credential: representative(&family.ehr),
        own: family.ehr,
        subject: family.child,
        refusal: "refused-not-represented",
    }
}

/// An app a professional launched for one patient, its token holding `patient/`
/// grants alone, beside a stranger who has an EHR.
async fn launched() -> Confined {
    let (db, svc) = service().await;
    let own = ehr(&svc, Some(LAUNCHED)).await;
    ehr(&svc, Some(STRANGER)).await;
    let app = router(Arc::clone(&svc), Arc::new(Professional)).await;
    let grants = json!({ "scope": "patient/composition-*.r patient/aql-*.s", "ehrId": own });
    Confined {
        _db: db,
        svc,
        app,
        credential: token("eva-login", &grants),
        own,
        subject: LAUNCHED.to_owned(),
        refusal: "refused-not-subject",
    }
}

/// What a client can tell two answers apart by: the status, the names of the
/// headers, and the body without the `instance` that names the request.
fn told((status, headers, body): &(StatusCode, HeaderMap, String)) -> Value {
    let mut names: Vec<&str> = headers.keys().map(header::HeaderName::as_str).collect();
    names.sort_unstable();
    let mut body: Value = serde_json::from_str(body).expect("a problem body");
    if let Some(members) = body.as_object_mut() {
        members.remove("instance");
    }
    json!({ "status": status.as_u16(), "headers": names, "body": body })
}

/// The `POST` of `body` to `path` as `credential`, with the `openehr-ehr-id`
/// header `scope` when one is given.
async fn post(
    app: &Router,
    path: &str,
    credential: &str,
    scope: Option<&str>,
    body: &Value,
) -> (StatusCode, HeaderMap, String) {
    let mut request = common::req("POST", common::full(path))
        .auth(credential)
        .header("Prefer", "return=representation")
        .accept("application/json");
    if let Some(ehr) = scope {
        request = request.header("openehr-ehr-id", ehr);
    }
    common::send(app, request.json(body.to_string()).build()).await
}

/// A cohort of the one subject `person`.
pub(crate) fn cohort(person: &str) -> Value {
    json!({
        "q": "SELECT e/ehr_id/value FROM EHR e",
        "subjects": [{ "id": person, "namespace": "demographic" }],
        "purpose": "TREAT"
    })
}

/// An `EXTRACT_SPEC` whose manifest names each of `subjects` by its id alone.
pub(crate) fn manifest(subjects: &[&str]) -> Value {
    let entities: Vec<Value> = subjects
        .iter()
        .map(|id| {
            json!({ "_type": "EXTRACT_ENTITY_MANIFEST", "extract_id_key": id,
                    "subject_id": id })
        })
        .collect();
    json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": {
            "_type": "DV_CODED_TEXT", "value": "openEHR EHR",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "803"
            }
        },
        "include_multimedia": false,
        "priority": 0,
        "link_depth": 0,
        "manifest": { "_type": "EXTRACT_MANIFEST", "entities": entities }
    })
}

/// A cohort query is refused with the same answer for a subject with an EHR and
/// for one with none, however the request is addressed.
async fn no_cohort_answers(caller: Confined) {
    let parameter = format!("/query/cohort?ehr_id={}", caller.own);
    let ways = [
        (parameter.as_str(), None),
        ("/query/cohort", Some(caller.own.as_str())),
        ("/query/cohort", None),
    ];
    for (path, scope) in ways {
        let mut answers = Vec::new();
        for subject in [STRANGER, NOBODY, caller.subject.as_str()] {
            let answer = post(
                &caller.app,
                path,
                &caller.credential,
                scope,
                &cohort(subject),
            )
            .await;
            assert_eq!(answer.0, StatusCode::FORBIDDEN, "{path}: {}", answer.2);
            answers.push(told(&answer));
        }
        assert_eq!(answers[0]["body"]["refusal"], json!(caller.refusal));
        assert_eq!(
            answers[0], answers[1],
            "{path}: one with an EHR, one without"
        );
        assert_eq!(answers[0], answers[2], "{path}: another's and the own");
    }
    // The question has an answer: a caller nothing confines gets it.
    let open = common::router_with(common::api_config(false), caller.svc).await;
    let (status, _, body) = post(&open, "/query/cohort", "", None, &cohort(STRANGER)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let served: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(served["meta"]["cohort"]["size"], json!(1), "{body}");
}

#[tokio::test]
async fn a_cohort_query_tells_a_person_nothing_of_others() {
    no_cohort_answers(person().await).await;
}

#[tokio::test]
async fn a_cohort_query_tells_a_representative_nothing_of_others() {
    no_cohort_answers(parent().await).await;
}

#[tokio::test]
async fn a_cohort_query_tells_an_app_launched_for_one_patient_nothing_of_others() {
    no_cohort_answers(launched().await).await;
}

/// An export by subject answers `404` for another person's record and for a
/// subject nobody holds a record of, alike, alone and beside the caller's own;
/// the own record alone is exported.
async fn no_export_tells_of_a_record(caller: Confined) {
    let own = caller.subject.as_str();
    let pairs: [(&[&str], &[&str]); 3] = [
        (&[STRANGER], &[NOBODY]),
        (&[own, STRANGER], &[own, NOBODY]),
        (&[STRANGER, own], &[NOBODY, own]),
    ];
    for (held, unknown) in pairs {
        let path = "/message/export";
        let held = post(&caller.app, path, &caller.credential, None, &manifest(held)).await;
        let unknown = post(
            &caller.app,
            path,
            &caller.credential,
            None,
            &manifest(unknown),
        )
        .await;
        assert_eq!(held.0, StatusCode::NOT_FOUND, "{}", held.2);
        assert_eq!(told(&held), told(&unknown), "another's and nobody's");
    }
    let (status, _, body) = post(
        &caller.app,
        "/message/export",
        &caller.credential,
        None,
        &manifest(&[own]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the own record: {body}");
    // The stranger's record is there: a caller nothing confines exports it.
    let open = common::router_with(common::api_config(false), caller.svc).await;
    let (status, _, body) = post(&open, "/message/export", "", None, &manifest(&[STRANGER])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_export_by_subject_tells_a_person_nothing_of_others() {
    no_export_tells_of_a_record(person().await).await;
}

#[tokio::test]
async fn an_export_by_subject_tells_a_representative_nothing_of_others() {
    no_export_tells_of_a_record(parent().await).await;
}

/// The stored templates and the versions of the query
/// [`no_definition_is_written`] names, which `credential` may read.
async fn definitions(app: &Router, credential: &str, own: &str) -> Vec<String> {
    let mut read = Vec::new();
    for path in [
        "/definition/template/adl1.4",
        "/definition/query/org.example::shared",
    ] {
        let request = common::req("GET", common::full(path))
            .auth(credential)
            .header("openehr-ehr-id", own)
            .accept("application/json")
            .build();
        let (status, body) = common::send_body(app, request).await;
        assert_eq!(status, StatusCode::OK, "{path} is read: {body}");
        read.push(body);
    }
    read
}

/// Every write of a shared definition as `credential`, the record `own` named
/// in the header a query route reads, answers `403`, and nothing is stored.
async fn no_definition_is_written(app: &Router, credential: &str, own: &str) {
    let before = definitions(app, credential, own).await;
    let writes = [
        ("PUT", "/definition/query/org.example::shared", "text/plain"),
        (
            "PUT",
            "/definition/query/org.example::shared/1.0.0",
            "text/plain",
        ),
        ("POST", "/definition/template/adl1.4", "application/xml"),
        ("POST", "/definition/template/adl2", "text/plain"),
        ("POST", "/definition/archetype/adl1.4", "text/plain"),
        ("POST", "/definition/archetype/adl2", "text/plain"),
    ];
    for (method, path, media) in writes {
        let body = if media == "application/xml" {
            common::ips_opt_xml()
        } else {
            "SELECT e/ehr_id/value FROM EHR e".to_owned()
        };
        let request = common::req(method, common::full(path))
            .auth(credential)
            .header("openehr-ehr-id", own)
            .header(header::CONTENT_TYPE, media)
            .body(body)
            .build();
        let (status, body) = common::send_body(app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
    }
    let after = definitions(app, credential, own).await;
    assert_eq!(before, after, "nothing is stored");
}

#[tokio::test]
async fn a_person_writes_no_shared_definition() {
    let caller = person().await;
    no_definition_is_written(&caller.app, &caller.credential, &caller.own).await;
    // The roles a token claims give the person none.
    let claims = token("eva-login", &json!({ "roles": ["CLINICIAN", "ADMIN"] }));
    no_definition_is_written(&caller.app, &claims, &caller.own).await;
    let gated = rbac_router(Arc::clone(&caller.svc), Arc::new(Patient)).await;
    no_definition_is_written(&gated, &caller.credential, &caller.own).await;
}

#[tokio::test]
async fn a_representative_writes_no_shared_definition() {
    let caller = parent().await;
    no_definition_is_written(&caller.app, &caller.credential, &caller.own).await;
    // A login that asserts no subject is bound by the record its request names.
    let login = token("rep-login", &json!({}));
    let request = common::req("PUT", common::full("/definition/query/org.example::shared"))
        .auth(&login)
        .header("openehr-ehr-id", &caller.own)
        .header(header::CONTENT_TYPE, "text/plain")
        .body("SELECT e/ehr_id/value FROM EHR e")
        .build();
    let (status, body) = common::send_body(&caller.app, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

/// A party source that binds every login to one `PERSON` that carries the
/// professional marker.
struct Professional;

impl BindingSource for Professional {}

impl PartySource for Professional {
    fn lookup<'a>(
        &'a self,
        _query: &'a Query<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Lookup, SourceError>> + Send + 'a>> {
        let record = PartyRecord::new(
            PartyRef::new("demographic", "PERSON", PERSON),
            PartyState::Active,
            Markers {
                professional: true,
                representative: false,
            },
        );
        Box::pin(async move { Ok(Lookup::Parties(vec![record])) })
    }
}

/// A bound login with no role passes the role gate for its own record alone, so
/// under the gate it writes no definition.
#[tokio::test]
async fn a_login_without_a_role_writes_no_shared_definition() {
    let (_db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    let app = rbac_router(Arc::clone(&svc), Arc::new(Professional)).await;
    no_definition_is_written(&app, &token("eva-login", &json!({})), &own).await;
}

/// `GET /access/reach` says so too, so a client offers no form that is refused.
#[tokio::test]
async fn the_reach_of_a_person_holds_no_definition() {
    let caller = person().await;
    let gated = rbac_router(Arc::clone(&caller.svc), Arc::new(Patient)).await;
    for app in [&caller.app, &gated] {
        let request = common::req("GET", format!("{}/access/reach", common::EXT))
            .auth(&caller.credential)
            .accept("application/json")
            .build();
        let (status, body) = common::send_body(app, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let reach: Value = serde_json::from_str(&body).expect("the reach");
        assert_eq!(reach["definitions"], json!(false), "{body}");
        assert_eq!(reach["records"], json!(true), "{body}");
    }
}
