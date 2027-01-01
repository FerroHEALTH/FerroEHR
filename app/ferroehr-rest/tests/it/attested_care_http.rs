// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `attested` care path at the wire (#6078): an external person
//! admitted under a federation agreement holds a care relationship to a
//! subject when its verified credential attests a current treatment context
//! for that subject and the controller's `ACCESS_POLICY.attested_care` names
//! the agreement (draft access control decision procedure, Holding a Care
//! Relationship). The relationship is never stored, and the access-log entry
//! names the assertion and the agreement (draft decision procedure,
//! Refusals). The issuer and the claims are the deployment's data; the CDR
//! names no national credential. Driven through the assembled router over a
//! real `FerroEhrService` on a real `PostgreSQL` 18. Our own design over the
//! draft access control package.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::access_policy::PolicyPrecondition;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::terminology::config::{OnError, TerminologyServerConfig};
use ferroehr::service::terminology::fhir::FhirTerminologyProvider;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::system_log::config::Retention;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use ferrohealth_smart::assurance::{AssuranceLevel, AssuranceSection};
use ferrohealth_smart::config::{AuthSection, IssuerEntry};
use ferrohealth_smart::federation::{FederationSection, Field, Mapping, Source};
use ferrohealth_smart::kind::IssuerKind;
use http::StatusCode;
use openehr_rm::draft::access_control::terminology::{
    TERMINOLOGY_ID_ACCESS, TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
};
use openehr_rm::prelude::EhrStatus;
use serde_json::{Value, json};
use sqlx::PgPool;
use tracing_subscriber::layer::SubscriberExt as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::agreement_parties::{Accessor, Terms};
use crate::common::{self, BASE};

/// The `federation` issuer.
const FEDERATION: &str = "https://attesting-federation.example";
/// This node's audience at that issuer.
const AUDIENCE: &str = "ferroehr-attested";
/// The read the agreement admits.
const READ: &str = "patient/composition-*.r";
/// The namespace the synthetic patient identifiers are assigned in.
const PATIENTS: &str = "urn:oid:2.999.1";
/// The patient the tests attest a treatment context for.
const PATIENT: &str = "SYNTHETIC-ATTESTED-1";
/// Another patient.
const OTHER_PATIENT: &str = "SYNTHETIC-ATTESTED-2";
/// The id of the synthetic treatment context assertion.
const ASSERTION: &str = "urn:example:assertion:trc-1";
/// The issuer of that assertion.
const ASSERTION_ISSUER: &str = "urn:example:assertion-service";

/// The issuer's `[auth.issuer.<name>.federation]` table: IHE IUA claims, and the
/// treatment context under `treatment`, as a deployment maps them.
fn federation_table() -> FederationSection {
    let claim = |path: &str| vec![Source::Claim(path.to_owned())];
    FederationSection {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(FEDERATION),
        contact_point: Some(false),
        mapping: Some(Mapping::Iua),
        fields: BTreeMap::from([
            (
                Field::ProfessionalCountryCode,
                claim("extensions.ihe_iua.country"),
            ),
            (
                Field::ProfessionalIssuingAuthorityName,
                claim("extensions.ihe_iua.issuing_authority"),
            ),
            (
                Field::ProviderIssuingAuthorityName,
                vec![Source::Constant("Registry".to_owned())],
            ),
            (Field::PatientId, claim("treatment.patient")),
            (Field::TrcId, claim("treatment.id")),
            (Field::TrcNotBefore, claim("treatment.not_before")),
            (Field::TrcNotOnOrAfter, claim("treatment.not_on_or_after")),
            (Field::AssertionIssuer, claim("treatment.issuer")),
            (Field::TrcCareRole, claim("treatment.care_role")),
        ]),
        countries: vec!["DE".to_owned()],
        issuing_authorities: vec!["Registry".to_owned()],
        provider_identifier_prefixes: vec!["urn:oid:2.999".to_owned()],
        ..FederationSection::default()
    }
}

/// The person agreement of the partner of [`FEDERATION`].
fn agreement() -> Terms {
    Terms::new(Accessor::Person, FEDERATION)
        .text("agreement_name", "Cross-border exchange")
        .text("agreement_version", "3")
        .text("gdpr_art_6_1", "e")
        .text("gdpr_art_9_2", "h")
        .text("read_scope", READ)
}

/// The router trusting [`FEDERATION`], whose partner holds [`agreement`],
/// over the local EHR index, an EHR with no settings `restricted` to the
/// callers a care relationship, a permit or a gate-keeper names when asked;
/// returns it with its service and pool.
async fn serve(restricted: bool) -> (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router) {
    serve_asking(restricted, None).await
}

/// [`serve`], asking `terminology` whether a code is of its value set.
async fn serve_asking(
    restricted: bool,
    terminology: Option<FhirTerminologyProvider>,
) -> (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router) {
    serve_under(restricted, terminology, agreement()).await
}

/// [`serve_asking`], the partner holding the agreement `terms`.
async fn serve_under(
    restricted: bool,
    terminology: Option<FhirTerminologyProvider>,
    terms: Terms,
) -> (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router) {
    let (served, _audit) = serve_until_stopped(restricted, terminology, terms).await;
    served
}

/// [`serve_under`], with the handle that stops the tasks of the access log.
async fn serve_until_stopped(
    restricted: bool,
    terminology: Option<FhirTerminologyProvider>,
    terms: Terms,
) -> (
    (testkit::TestDb, PgPool, Arc<FerroEhrService>, Router),
    AuditHandle,
) {
    let (db, pool) = common::migrated_pool().await;
    let (sender, audit): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let mut svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_ehr_index(EhrIndexProvider::Local)
        .with_audit(sender)
        .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone()));
    if let Some(terminology) = terminology {
        svc = svc.with_terminology_server(Arc::new(terminology));
    }
    let svc = Arc::new(svc);
    let mut auth = common::auth(AuthSection {
        issuer: common::named([IssuerEntry {
            issuer: ferrohealth_secret::secret_url::SecretUrl::new(FEDERATION),
            kind: Some(IssuerKind::Federation),
            audience: vec![AUDIENCE.to_owned()],
            jwks_file: common::jwks_file().display().to_string(),
            assurance: Some(AssuranceSection {
                levels: BTreeMap::from([("high".to_owned(), AssuranceLevel::High)]),
                ..AssuranceSection::default()
            }),
            federation: Some(federation_table()),
            ..IssuerEntry::default()
        }]),
        ..AuthSection::default()
    });
    auth.shared.enabled = true;
    svc.grants()
        .set_ceiling(crate::agreement_parties::ceiling());
    svc.grants()
        .set_federation(ferroehr::config::federation::trust(
            &auth.shared,
            &[],
            Retention::Years(10),
        ));
    crate::agreement_parties::commit(&svc, FEDERATION, &["remote-portal"], &[terms])
        .await
        .expect("the agreement commits");
    let mut config = AppConfig {
        auth,
        ..common::api_config(true)
    };
    config.public_root = Some(
        ferroehr::config::server::PublicRoot::new("https://ehr.example", "")
            .expect("a public root"),
    );
    let authz = restricted.then(|| {
        let mut authz = ferroehr::config::authz::AuthzConfig::default();
        authz.rbac.enabled = false;
        authz.rbac.ehr_access_default = ferroehr::config::authz::EhrAccessDefault::Restricted;
        ferroehr_rest::extensions::access::authz::AuthzHandle::build(&authz, &config.api.base_path)
            .map(Arc::new)
    });
    let app = common::build_full(
        config,
        Arc::clone(&svc),
        authz.flatten(),
        Observability::default(),
    )
    .await;
    ((db, pool, svc, app), audit)
}

/// The container of the agreement `ROLE` the partner's grant is held in.
async fn agreement_role(pool: &PgPool) -> String {
    let role: uuid::Uuid = sqlx::query_scalar(
        "SELECT role_id FROM party.binding_capability WHERE operation = 'federated_person_access'",
    )
    .fetch_one(pool)
    .await
    .expect("the agreement ROLE");
    role.to_string()
}

/// Creates the EHR whose `EHR_STATUS` names the patient `id` under
/// [`PATIENTS`]; returns its id.
async fn patient_ehr(svc: &FerroEhrService, id: &str) -> String {
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": { "_type": "PARTY_SELF", "external_ref": {
            "_type": "PARTY_REF", "namespace": PATIENTS, "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": id } } },
        "is_queryable": true,
        "is_modifiable": true
    });
    let status =
        openehr_its::json::from_canonical_value::<EhrStatus>(&status).expect("an EHR_STATUS");
    let (ehr_id, _) = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status))))
        .await
        .expect("the EHR commits");
    ehr_id.to_string()
}

/// A coded term of `terminology`.
fn coded(terminology: &str, code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
}

/// One controller rule of `effect` with `extra` members.
fn rule(effect: &str, extra: &Value) -> Value {
    let mut rule = json!({ "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": "Care rule" },
        "archetype_node_id": "id15",
        "kind": coded(TERMINOLOGY_ID_ACCESS, "controller_rule"),
        "effect": coded(TERMINOLOGY_ID_CONSENT_PROVISION_TYPE, effect),
        "emergency_override": false });
    if let (Some(rule), Some(extra)) = (rule.as_object_mut(), extra.as_object()) {
        rule.extend(extra.clone());
    }
    rule
}

/// The controller's policy: an access service reads only in a care
/// relationship (a deny with a permit exception naming `care`), with
/// `attested_care` holding `attested` when given.
fn policy(attested: Option<Value>) -> Value {
    policy_in(attested, &json!({}))
}

/// [`policy`], its care scope also holding `care` (such as `care_path`).
fn policy_in(attested: Option<Value>, care: &Value) -> Value {
    let archetype = "openEHR-EHR-ACCESS_POLICY.controller.v1";
    let mut scope = json!({ "_type": "ACCESS_ACTOR_SCOPE",
        "relationship": coded(TERMINOLOGY_ID_ACCESS, "care") });
    if let (Some(scope), Some(care)) = (scope.as_object_mut(), care.as_object()) {
        scope.extend(care.clone());
    }
    let care_rule = rule(
        "deny",
        &json!({
            "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
                "caller_kind": coded(TERMINOLOGY_ID_ACCESS, "access_service") }],
            "exceptions": [rule("permit", &json!({ "applies_to": [scope] }))] }),
    );
    let mut body = json!({
        "_type": "ACCESS_POLICY",
        "name": { "_type": "DV_TEXT", "value": "Attested care policy" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "controller": { "_type": "PARTY_REF", "namespace": "demographic", "type": "ORGANISATION",
            "id": { "_type": "HIER_OBJECT_ID", "value": "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7" } },
        "care_relationship_required": false,
        "purpose_required": false,
        "rules": [care_rule]
    });
    if let Some(attested) = attested {
        body["attested_care"] = json!([attested]);
    }
    body
}

/// An `attested_care` entry naming the agreement `ROLE` container `role`,
/// under `issuer` when given.
fn naming(role: &str, issuer: Option<&str>) -> Value {
    let mut named = json!({ "_type": "DV_IDENTIFIER", "id": role });
    if let Some(issuer) = issuer {
        named["issuer"] = json!(issuer);
    }
    named
}

/// Commits `body` as the access policy through `svc`, then reads it in.
async fn commit(svc: &FerroEhrService, body: &Value) {
    svc.put_access_policy(&PolicyPrecondition::Create, body)
        .await
        .expect("the policy commits");
    svc.read_access_policy().await.expect("the policy reads");
}

/// A professional's token in the launch context of `ehr`, attesting a
/// treatment context for `patient` whose window ends `ends_in` seconds from
/// now, when a patient is given.
fn token(ehr: &str, patient: Option<&str>, ends_in: i64) -> String {
    token_in_role(ehr, patient, ends_in, None)
}

/// [`token`], the treatment context attesting the care role `role`, a
/// FHIR Coding `{ system, code }`, when given.
fn token_in_role(ehr: &str, patient: Option<&str>, ends_in: i64, role: Option<Value>) -> String {
    common::bearer(&claims_in_role(ehr, patient, ends_in, role))
}

/// The claims of [`token_in_role`].
fn claims_in_role(ehr: &str, patient: Option<&str>, ends_in: i64, role: Option<Value>) -> Value {
    let now = jiff::Timestamp::now().as_second();
    let mut claims = json!({
        "iss": FEDERATION, "aud": AUDIENCE, "exp": now + 3600, "scope": READ,
        "sub": "hp-remote-1", "acr": "high", "client_id": "remote-portal", "ehrId": ehr,
        "extensions": { "ihe_iua": {
            "subject_name": "Dr Remote",
            "subject_role": "doctor",
            "national_provider_identifier": "hp-1",
            "subject_organization_id": "urn:oid:2.999.7",
            "subject_organization": "Remote clinic",
            "country": "DE",
            "issuing_authority": "Registry",
        } },
    });
    if let Some(patient) = patient {
        claims["treatment"] = json!({
            "patient": format!("{PATIENTS}|{patient}"),
            "id": ASSERTION,
            "issuer": ASSERTION_ISSUER,
            "not_before": now - 3600,
            "not_on_or_after": now + ends_in,
        });
        if let Some(role) = role {
            claims["treatment"]["care_role"] = json!([role]);
        }
    }
    claims
}

/// The status of a read of the EHR `ehr` with `credential`.
async fn read(app: &Router, ehr: &str, credential: &str) -> StatusCode {
    let request = common::req("GET", format!("{BASE}/ehr/{ehr}"))
        .auth(credential)
        .accept("application/json");
    common::send_body(app, request.build()).await.0
}

/// With `attested_care` void the path is off: a caller whose credential
/// attests a current treatment context for the subject matches no care
/// rule and is refused.
#[tokio::test]
async fn with_attested_care_off_an_attested_caller_matches_no_care_rule() {
    let (_db, _pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    commit(&svc, &policy(None)).await;
    assert_eq!(
        read(&app, &target, &token(&target, Some(PATIENT), 600)).await,
        StatusCode::FORBIDDEN
    );
}

/// With the agreement named, a current attestation for the subject admits
/// the caller, and an attestation for another subject, an expired one, one
/// under an agreement the policy does not name and a credential that attests
/// nothing admit nothing.
#[tokio::test]
async fn an_attestation_admits_only_for_its_subject_while_current_under_a_named_agreement() {
    let (_db, pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    patient_ehr(&svc, OTHER_PATIENT).await;
    let role = agreement_role(&pool).await;
    commit(&svc, &policy(Some(naming(&role, Some(FEDERATION))))).await;

    let attested = token(&target, Some(PATIENT), 600);
    assert_eq!(read(&app, &target, &attested).await, StatusCode::OK);
    for (case, credential) in [
        ("another subject", token(&target, Some(OTHER_PATIENT), 600)),
        ("expired", token(&target, Some(PATIENT), -1)),
        ("no treatment context", token(&target, None, 0)),
    ] {
        assert_eq!(
            read(&app, &target, &credential).await,
            StatusCode::FORBIDDEN,
            "{case}"
        );
    }
}

/// The patient index states the number of [`PATIENT`] for two others as well.
async fn state_for_two(pool: &PgPool) {
    crate::contact_point_http::stated_for(pool, (PATIENTS, PATIENT), &["pix-a", "pix-b"]).await;
}

/// The attested caller knows the patient by the number alone. One the patient index states
/// for two patients admits nothing, and the refusal says why, until the
/// index states it for one (#8857).
#[tokio::test]
async fn an_attestation_by_a_number_of_two_patients_admits_nothing_and_says_so() {
    let (_db, pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit(&svc, &policy(Some(naming(&role, Some(FEDERATION))))).await;
    let attested = token(&target, Some(PATIENT), 600);
    assert_eq!(read(&app, &target, &attested).await, StatusCode::OK);

    state_for_two(&pool).await;
    let request = common::req("GET", format!("{BASE}/ehr/{target}"))
        .auth(&attested)
        .accept("application/json");
    let (status, body) = common::send_body(&app, request.build()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains(crate::contact_point_http::SHARED), "{body}");
    assert!(!body.contains(PATIENT), "no number in it: {body}");
    crate::party_binding_http::shared_number_rows(&pool, 1).await;

    sqlx::query("DELETE FROM party.pmir_number_claim")
        .execute(&pool)
        .await
        .expect("the index states it for one");
    assert_eq!(read(&app, &target, &attested).await, StatusCode::OK);
}

/// A number the store cannot place now admits nothing and says so. It is a refusal of this
/// way to the record alone, so the evaluator still judges every other one (#8881).
#[tokio::test]
async fn an_attestation_by_a_closed_number_admits_nothing_and_says_so() {
    let (_db, pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit(&svc, &policy(Some(naming(&role, Some(FEDERATION))))).await;
    crate::contact_point_http::close_number(&pool, (PATIENTS, PATIENT)).await;
    let request = common::req("GET", format!("{BASE}/ehr/{target}"))
        .auth(&token(&target, Some(PATIENT), 600))
        .accept("application/json");
    let (status, body) = common::send_body(&app, request.build()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("cannot be said now"), "{body}");
    assert!(!body.contains(PATIENT), "no number in it: {body}");
}

/// The answers to an attested caller's `queries` in the EHR of [`PATIENT`], which holds no
/// document, under `policy` over the agreement `ROLE` it names; `shared` when the patient
/// index states the number for two others as well.
async fn queried(
    policy: fn(Value) -> Value,
    shared: bool,
    queries: &[&str],
) -> Vec<(StatusCode, String)> {
    const QUERY: &str = "patient/aql-*.s";
    let terms = agreement().also("read_scope", QUERY);
    let (_db, pool, svc, app) = Box::pin(serve_under(false, None, terms)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit(&svc, &policy(naming(&role, Some(FEDERATION)))).await;
    if shared {
        state_for_two(&pool).await;
    }
    let mut claims = claims_in_role(&target, Some(PATIENT), 600, None);
    claims["scope"] = json!(format!("{READ} {QUERY}"));
    let credential = common::bearer(&claims);
    let mut answers = Vec::with_capacity(queries.len());
    for query in queries {
        let request = common::req("POST", format!("{BASE}/query/aql"))
            .auth(&credential)
            .accept("application/json")
            .header("openehr-ehr-id", &target)
            .json(json!({ "q": query }).to_string());
        let (status, body) = common::send_body(&app, request.build()).await;
        assert!(!body.contains(PATIENT), "no number in it: {body}");
        answers.push((status, body));
    }
    answers
}

/// Each of `queries` answers `rows` to a caller whose number is one patient's, and is
/// refused with its reason once it is a number of two (#8857).
async fn refused_by_a_number_of_two(policy: fn(Value) -> Value, queries: &[(&str, Value)]) {
    let texts: Vec<&str> = queries.iter().map(|(query, _)| *query).collect();
    let answers = Box::pin(queried(policy, false, &texts)).await;
    for ((query, rows), (status, body)) in queries.iter().zip(answers) {
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
        assert_eq!(&answer["rows"], rows, "{query}: nothing is recorded");
    }
    let answers = Box::pin(queried(policy, true, &texts)).await;
    for (query, (status, body)) in texts.iter().zip(answers) {
        assert_eq!(status, StatusCode::FORBIDDEN, "{query}: {body}");
        assert!(body.contains(crate::contact_point_http::SHARED), "{body}");
    }
}

/// The policy that asks care of the caller for every document.
fn care_only(named: Value) -> Value {
    policy(Some(named))
}

/// The policy that asks care of the caller for the patient summaries alone.
fn care_for_summaries(named: Value) -> Value {
    let mut body = policy(Some(named));
    body["rules"][0]["data"] = json!([{ "_type": "ACCESS_DATA_SCOPE",
        "templates": ["International Patient Summary"] }]);
    body
}

/// The policy that asks no care of the caller.
fn no_care(named: Value) -> Value {
    let mut body = policy(Some(named));
    body.as_object_mut().map(|body| body.remove("rules"));
    body
}

/// An empty answer says that nothing is recorded. A caller who holds no record by a number
/// of two patients is told so instead (#8857).
#[tokio::test]
async fn an_empty_query_by_a_number_of_two_patients_is_refused_with_its_reason() {
    let documents = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    Box::pin(refused_by_a_number_of_two(
        care_only,
        &[(documents, json!([]))],
    ))
    .await;
}

/// An aggregate over nothing answers one row, a 0 or a null, which says that nothing is
/// recorded as an empty answer does. The caller may read
/// part of the record, so the query runs (#8857).
#[tokio::test]
async fn an_aggregate_over_nothing_by_a_number_of_two_patients_is_refused_with_its_reason() {
    let queries = [
        (
            "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c",
            json!([[0]]),
        ),
        (
            "SELECT COUNT(*) FROM EHR e CONTAINS COMPOSITION c",
            json!([[0]]),
        ),
        (
            "SELECT MAX(c/context/start_time/value) FROM EHR e CONTAINS COMPOSITION c",
            json!([[null]]),
        ),
    ];
    Box::pin(refused_by_a_number_of_two(care_for_summaries, &queries)).await;
}

/// A row of constants names nothing it was read from, so it can say that a record holds no
/// document while the caller may not read the ones it holds (#8857).
#[tokio::test]
async fn a_row_of_constants_by_a_number_of_two_patients_is_refused_with_its_reason() {
    let none = "SELECT 'none' AS documents FROM EHR e NOT CONTAINS COMPOSITION c";
    let queries = [(none, json!([["none"]]))];
    Box::pin(refused_by_a_number_of_two(care_for_summaries, &queries)).await;
}

/// An aggregate that read the record answers beside a number of two patients: what it read
/// needed no care of the caller.
#[tokio::test]
async fn an_aggregate_that_read_the_record_is_answered_beside_a_number_of_two_patients() {
    let records = "SELECT COUNT(e/ehr_id/value) FROM EHR e";
    for (status, body) in Box::pin(queried(care_for_summaries, true, &[records])).await {
        assert_eq!(status, StatusCode::OK, "{body}");
        let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
        assert_eq!(answer["rows"], json!([[1]]), "{body}");
    }
}

/// Where the policy asks no care of the caller, the number opened nothing for them, and
/// their empty answer is true.
#[tokio::test]
async fn an_empty_query_that_needs_no_care_is_answered_beside_a_number_of_two_patients() {
    let queries = [
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
        "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c",
    ];
    for (status, body) in Box::pin(queried(no_care, true, &queries)).await {
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

/// An attestation under an agreement the policy does not name admits
/// nothing.
#[tokio::test]
async fn an_attestation_under_an_agreement_the_policy_does_not_name_admits_nothing() {
    let (_db, _pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    commit(
        &svc,
        &policy(Some(naming(&uuid::Uuid::now_v7().to_string(), None))),
    )
    .await;
    assert_eq!(
        read(&app, &target, &token(&target, Some(PATIENT), 600)).await,
        StatusCode::FORBIDDEN
    );
}

/// The access-log entry of an access the attested path admitted names the
/// treatment relationship by the assertion it rests on and the agreement it
/// was attested under. The EHR is restricted, so the care relationship is
/// what admits the access, and with no attestation the same read is
/// refused.
#[tokio::test]
async fn the_access_log_names_the_assertion_and_the_agreement() {
    let (_db, pool, svc, app) = Box::pin(serve(true)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    let mut body = policy(Some(naming(&role, None)));
    if let Some(members) = body.as_object_mut() {
        members.remove("rules");
    }
    commit(&svc, &body).await;
    assert_eq!(
        read(&app, &target, &token(&target, None, 0)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read(&app, &target, &token(&target, Some(PATIENT), 600)).await,
        StatusCode::OK
    );
    let kept = crate::access_log_http::entries(&pool, 1, |stored| {
        stored.ehr_id.as_deref() == Some(target.as_str())
            && stored.result.as_deref() == Some("granted")
    })
    .await;
    let entry: Value = serde_json::from_str(&kept[0].content).expect("a canonical entry");
    let grounds = entry["authorisations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let care = grounds
        .iter()
        .find(|ground| ground["kind"]["value"] == "treatment relationship")
        .unwrap_or_else(|| panic!("a treatment relationship ground: {entry}"));
    assert_eq!(care["reference"]["id"], ASSERTION, "{entry}");
    assert_eq!(care["reference"]["issuer"], ASSERTION_ISSUER, "{entry}");
    assert_eq!(care["name"], "Cross-border exchange", "{entry}");
    assert_eq!(care["version"], "3", "{entry}");
    assert_eq!(
        care["care"]["_type"], "ACCESS_ATTESTED_CARE_GROUND",
        "the ground names the attested relationship: {entry}"
    );
}

/// A policy whose `attested_care` names the agreement under another issuer
/// than its partner's, or names under an issuer an id that is no agreement
/// `ROLE`, is refused `422` naming the element; the partner's own issuer is
/// accepted.
#[tokio::test]
async fn an_attested_agreement_under_another_issuer_is_refused_naming_the_element() {
    let (_db, pool, svc, _app) = Box::pin(serve(false)).await;
    let role = agreement_role(&pool).await;
    for named in [
        naming(&role, Some("https://other-federation.example")),
        naming(&uuid::Uuid::now_v7().to_string(), Some(FEDERATION)),
        naming("urn:example:agreement", Some(FEDERATION)),
    ] {
        let refused = svc
            .put_access_policy(&PolicyPrecondition::Create, &policy(Some(named.clone())))
            .await
            .expect_err("the policy is refused");
        assert!(
            matches!(&refused, ServiceError::ValidationFailed(wrong)
                if wrong.iter().any(|v| v.path == "/attested_care/0/issuer")),
            "a 422 naming the element, {named}: {refused:?}"
        );
    }
    commit(&svc, &policy(Some(naming(&role, Some(FEDERATION))))).await;
}

/// A rule's `care_path` and `care_roles` read the attested relationship: one
/// naming `attested`, or the role `PART` the credential holds it in, admits
/// the attested caller, and one naming `direct` or another role does not,
/// since no path implies another and no role another (draft decision
/// procedure, Holding a Care Relationship).
#[tokio::test]
async fn a_rule_names_the_attested_path_and_its_role() {
    let participation = "HL7_ParticipationType";
    for (care, expected) in [
        (
            json!({ "care_path": coded(TERMINOLOGY_ID_ACCESS, "attested") }),
            StatusCode::OK,
        ),
        (
            json!({ "care_roles": [coded(participation, "PART")] }),
            StatusCode::OK,
        ),
        (
            json!({ "care_path": coded(TERMINOLOGY_ID_ACCESS, "direct") }),
            StatusCode::FORBIDDEN,
        ),
        (
            json!({ "care_roles": [coded(participation, "RESP")] }),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (_db, pool, svc, app) = Box::pin(serve(false)).await;
        let target = patient_ehr(&svc, PATIENT).await;
        let role = agreement_role(&pool).await;
        commit(&svc, &policy_in(Some(naming(&role, None)), &care)).await;
        assert_eq!(
            read(&app, &target, &token(&target, Some(PATIENT), 600)).await,
            expected,
            "{care}"
        );
    }
}

/// The treatment relationship ground of the granted access-log entry for
/// `target`.
async fn treatment_ground(pool: &PgPool, target: &str) -> Value {
    let kept = crate::access_log_http::entries(pool, 1, |stored| {
        stored.ehr_id.as_deref() == Some(target) && stored.result.as_deref() == Some("granted")
    })
    .await;
    let entry: Value = serde_json::from_str(&kept[0].content).expect("a canonical entry");
    entry["authorisations"]
        .as_array()
        .and_then(|grounds| {
            grounds
                .iter()
                .find(|ground| ground["kind"]["value"] == "treatment relationship")
                .cloned()
        })
        .unwrap_or_else(|| panic!("a treatment relationship ground: {entry}"))
}

/// An access a rule's permit exception admits through the attested path
/// records the care ground the decision used, in the attested form: its path,
/// its role, the assertion and the agreement (#6173). The record is open, so
/// only the controller rule's exception reads care.
#[tokio::test]
async fn an_access_a_rules_exception_admits_records_the_attested_care_ground() {
    let (_db, pool, svc, app) = Box::pin(serve(false)).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit(&svc, &policy(Some(naming(&role, None)))).await;
    assert_eq!(
        read(&app, &target, &token(&target, Some(PATIENT), 600)).await,
        StatusCode::OK
    );
    let care = &treatment_ground(&pool, &target).await["care"];
    assert_eq!(care["_type"], "ACCESS_ATTESTED_CARE_GROUND", "{care}");
    assert_eq!(
        care["path"]["defining_code"]["code_string"], "attested",
        "{care}"
    );
    assert_eq!(
        care["role"]["defining_code"]["code_string"], "PART",
        "{care}"
    );
    assert_eq!(care["assertion"]["id"], ASSERTION, "{care}");
    assert_eq!(care["assertion"]["issuer"], ASSERTION_ISSUER, "{care}");
    assert_eq!(care["agreement"]["id"], role.as_str(), "{care}");
    assert_eq!(care["agreement"]["issuer"], FEDERATION, "{care}");
    assert!(
        care.get("carer").is_none() && care.get("provider").is_none(),
        "{care}"
    );
}

/// The care role a credential attests in `trc.care_role` is the attested
/// relationship's role: a rule naming it admits the caller and one naming
/// `PART` no longer does, and a role of another terminology counts as none,
/// so the relationship keeps `PART` (draft decision procedure, Holding a Care
/// Relationship, `attested`).
#[tokio::test]
async fn the_attested_care_role_is_the_relationship_s_role() {
    let participation = "HL7_ParticipationType";
    let attending = json!({ "system": participation, "code": "ATND" });
    let elsewhere = json!({ "system": "urn:example:roles", "code": "ATND" });
    for (attested, named, expected) in [
        (&attending, "ATND", StatusCode::OK),
        (&attending, "PART", StatusCode::FORBIDDEN),
        (&elsewhere, "PART", StatusCode::OK),
        (&elsewhere, "ATND", StatusCode::FORBIDDEN),
    ] {
        let (_db, pool, svc, app) = Box::pin(serve(false)).await;
        let target = patient_ehr(&svc, PATIENT).await;
        let role = agreement_role(&pool).await;
        let care = json!({ "care_roles": [coded(participation, named)] });
        commit(&svc, &policy_in(Some(naming(&role, None)), &care)).await;
        let credential = token_in_role(&target, Some(PATIENT), 600, Some(attested.clone()));
        assert_eq!(
            read(&app, &target, &credential).await,
            expected,
            "attested {attested}, the rule names {named}"
        );
    }
}

/// Settings that mark the record `level` as the controller.
fn marked(level: &str) -> Value {
    let mut settings = common::directive_settings(&[]);
    settings["marking"] = json!({ "_type": "CONFIDENTIALITY_MARKING",
        "confidentiality": coded("HL7_Confidentiality", level),
        "set_by": { "_type": "PARTY_IDENTIFIED", "name": "privacy officer" },
        "set_at": { "_type": "DV_DATE_TIME", "value": "2026-11-19T10:00:00Z" },
        "reason": { "_type": "DV_TEXT", "value": "public figure" } });
    settings
}

/// A rule limits attested callers by confidentiality: on a record marked
/// `R`, an attested caller is refused `refused-confidentiality` until a
/// permit whose actor scope names the `attested` path clears `R`, and a
/// permit that clears `R` for the `direct` path alone clears no attested
/// caller (draft decision procedure, step 6; #6078).
#[tokio::test]
async fn an_attested_caller_reads_a_restricted_record_only_where_a_rule_clears_it() {
    let clearing = |path: &str| {
        rule(
            "permit",
            &json!({
                "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
                    "relationship": coded(TERMINOLOGY_ID_ACCESS, "care"),
                    "care_path": coded(TERMINOLOGY_ID_ACCESS, path) }],
                "data": [{ "_type": "ACCESS_DATA_SCOPE",
                    "confidentialities": [coded("HL7_Confidentiality", "R")] }] }),
        )
    };
    for (case, extra, expected) in [
        ("no clearing rule", None, StatusCode::FORBIDDEN),
        (
            "a rule clearing R for the direct path",
            Some(clearing("direct")),
            StatusCode::FORBIDDEN,
        ),
        (
            "a rule clearing R for the attested path",
            Some(clearing("attested")),
            StatusCode::OK,
        ),
    ] {
        let (_db, pool, svc, app) = Box::pin(serve(false)).await;
        let target = patient_ehr(&svc, PATIENT).await;
        common::commit_access_settings(&svc, target.parse().expect("an EHR id"), marked("R")).await;
        let role = agreement_role(&pool).await;
        let mut body = policy(Some(naming(&role, None)));
        if let (Some(extra), Some(rules)) = (extra, body["rules"].as_array_mut()) {
            rules.push(extra);
        }
        commit(&svc, &body).await;
        let request = common::req("GET", format!("{BASE}/ehr/{target}"))
            .auth(&token(&target, Some(PATIENT), 600))
            .accept("application/json")
            .prefer_representation();
        let (status, answer) = common::send_body(&app, request.build()).await;
        assert_eq!(status, expected, "{case}: {answer}");
        if expected == StatusCode::FORBIDDEN {
            let problem: Value = serde_json::from_str(&answer).expect("a problem body");
            assert_eq!(
                problem["refusal"],
                json!("refused-confidentiality"),
                "{case}: {answer}"
            );
        }
    }
}

/// The value set the policy of [`bound_policy`] binds care roles to.
const CARE_ROLE_VS: &str = "http://terminology.example/ValueSet/care-role";
/// The code system of the care roles the tests name.
const PARTICIPATION: &str = "HL7_ParticipationType";

/// The client of the terminology server at `base`, under `on_error`.
fn terminology_at(base: &str, on_error: OnError) -> FhirTerminologyProvider {
    let cfg = TerminologyServerConfig {
        endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(base),
            timeout: ferrohealth_config::units::Duration::from_millis(800),
            ..ferrohealth_smart::config::endpoint::EndpointSection::default()
        },
        on_error,
    };
    FhirTerminologyProvider::new(&cfg).expect("the terminology client builds")
}

/// A terminology server that answers every membership question with `answer`.
async fn answering(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ValueSet/$validate-code"))
        .respond_with(answer)
        .mount(&server)
        .await;
    server
}

/// A `200` answer whose `result` is `held`, with the issue `issue` of the
/// `tx-issue-type` code system when given.
fn verdict(held: bool, issue: Option<&str>) -> ResponseTemplate {
    let mut parameters = vec![json!({ "name": "result", "valueBoolean": held })];
    if let Some(issue) = issue {
        parameters.push(json!({ "name": "issues", "resource": outcome(issue) }));
    }
    ResponseTemplate::new(200)
        .set_body_json(json!({ "resourceType": "Parameters", "parameter": parameters }))
}

/// A `200` answer whose `result` is `false` beside the parameter `name`, which
/// names the code system the server lacks
/// (<https://hl7.org/fhir/uv/tx-ecosystem/requirements.html>).
fn lacking(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "resourceType": "Parameters",
        "parameter": [{ "name": "result", "valueBoolean": false },
            { "name": name, "valueCanonical": "http://terminology.example/CodeSystem/role" }] }))
}

/// An `OperationOutcome` with one issue coded `issue` in `tx-issue-type`.
fn outcome(issue: &str) -> Value {
    json!({ "resourceType": "OperationOutcome", "issue": [{ "severity": "error",
        "code": "processing", "details": { "coding": [{
            "system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
            "code": issue }] } }] })
}

/// A policy that binds `care_role` to [`CARE_ROLE_VS`], names the agreement
/// `role` and holds one rule about the care role `named`: a deny of it, or the
/// permit exception to a deny of every access service.
fn bound_policy(role: &str, effect: &str, named: &str) -> Value {
    let care = json!({ "care_roles": [coded(PARTICIPATION, named)] });
    let mut body = policy_in(Some(naming(role, None)), &care);
    if effect == "deny" {
        body["rules"] = json!([rule(
            "deny",
            &json!({ "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
                "relationship": coded(TERMINOLOGY_ID_ACCESS, "care"),
                "care_roles": [coded(PARTICIPATION, named)] }] }),
        )]);
    }
    body["value_sets"] = json!([{ "_type": "ACCESS_VALUE_SET",
        "binding": coded(TERMINOLOGY_ID_ACCESS, "care_role"),
        "value_set": { "_type": "DV_URI", "value": CARE_ROLE_VS } }]);
    body
}

/// Commits `body` through a replica of its own, whose terminology server holds
/// every code, and returns the version's uid.
async fn put_through_another_replica(
    pool: &PgPool,
    precondition: &PolicyPrecondition,
    body: &Value,
) -> String {
    let known = answering(verdict(true, None)).await;
    let writer = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
        .with_terminology_server(Arc::new(terminology_at(&known.uri(), OnError::Refuse)));
    writer
        .put_access_policy(precondition, body)
        .await
        .expect("the policy commits")
        .version_uid
}

/// Commits `body` through a writer whose terminology server holds every code,
/// then has `svc` read it: the server `svc` asks may since have lost them.
async fn commit_while_known(pool: &PgPool, svc: &FerroEhrService, body: &Value) {
    put_through_another_replica(pool, &PolicyPrecondition::Create, body).await;
    svc.read_access_policy().await.expect("the policy reads");
}

/// The credential that attests the care role `ATND` for [`PATIENT`].
fn attending(target: &str) -> String {
    let role = json!({ "system": PARTICIPATION, "code": "ATND" });
    token_in_role(target, Some(PATIENT), 600, Some(role))
}

/// The status of a read by an attending caller under each rule of
/// [`bound_policy`], in the order deny `PART`, deny `ATND`, permit `PART`,
/// permit `ATND`, while the terminology server at `base` is asked.
async fn decided(base: &str, on_error: OnError) -> [StatusCode; 4] {
    let mut decided = [StatusCode::IM_A_TEAPOT; 4];
    let rules = [
        ("deny", "PART"),
        ("deny", "ATND"),
        ("permit", "PART"),
        ("permit", "ATND"),
    ];
    for (slot, (effect, named)) in decided.iter_mut().zip(rules) {
        let terminology = terminology_at(base, on_error);
        let ((_db, pool, svc, app), audit) =
            Box::pin(serve_until_stopped(false, Some(terminology), agreement())).await;
        let target = patient_ehr(&svc, PATIENT).await;
        let role = agreement_role(&pool).await;
        commit_while_known(&pool, &svc, &bound_policy(&role, effect, named)).await;
        *slot = read(&app, &target, &attending(&target)).await;
        // NOTE: our own design (#8676), a case that takes many clones ends the sessions of each,
        // since the shared test server counts one pool for each test process.
        audit.shutdown(std::time::Duration::from_secs(5)).await;
        pool.close().await;
    }
    decided
}

/// A role the value set holds is the relationship's role, so the rules about it
/// decide and the rules about `PART` do not (draft decision procedure, Holding a
/// Care Relationship, `attested`).
#[tokio::test]
async fn a_checked_attested_role_decides_the_rules_that_name_it() {
    let server = answering(verdict(true, None)).await;
    assert_eq!(
        decided(&server.uri(), OnError::Accept).await,
        [
            StatusCode::OK,
            StatusCode::FORBIDDEN,
            StatusCode::FORBIDDEN,
            StatusCode::OK,
        ]
    );
}

/// A role the terminology server judges wrong is `PART` under either setting of
/// `terminology.on_error`, whether it says so in a `200` or refuses the question
/// with the issue `invalid-code`.
#[tokio::test]
async fn a_wrong_attested_role_is_part_whatever_on_error_says() {
    for on_error in [OnError::Accept, OnError::Refuse] {
        for answer in [
            verdict(false, None),
            ResponseTemplate::new(422).set_body_json(outcome("invalid-code")),
        ] {
            let server = answering(answer).await;
            assert_eq!(
                decided(&server.uri(), on_error).await,
                [
                    StatusCode::FORBIDDEN,
                    StatusCode::OK,
                    StatusCode::OK,
                    StatusCode::FORBIDDEN,
                ],
                "{on_error:?}"
            );
        }
    }
}

/// Where the answer turns on a role nobody could check, the request is answered
/// `503` under either setting of `terminology.on_error`, and no permit and no deny
/// is decided on it (our own design).
#[tokio::test]
async fn an_unchecked_attested_role_decides_no_rule() {
    for on_error in [OnError::Accept, OnError::Refuse] {
        for (case, answer) in [
            (
                "a false for an unknown code system",
                verdict(false, Some("not-found")),
            ),
            (
                "a false that names the unknown code system",
                lacking("x-unknown-system"),
            ),
            (
                "a false caused by an unknown code system",
                lacking("x-caused-by-unknown-system"),
            ),
            (
                "a refusal for an unknown code system",
                ResponseTemplate::new(404).set_body_json(outcome("not-found")),
            ),
            ("a bare 404", ResponseTemplate::new(404)),
            ("a fault", ResponseTemplate::new(500)),
        ] {
            let server = answering(answer).await;
            assert_eq!(
                decided(&server.uri(), on_error).await,
                [StatusCode::SERVICE_UNAVAILABLE; 4],
                "{case}, {on_error:?}"
            );
        }
        // NOTE: RFC 5737 §3, TEST-NET-1 is never routed, so the connection fails as in an outage.
        assert_eq!(
            decided("http://192.0.2.1:1", on_error).await,
            [StatusCode::SERVICE_UNAVAILABLE; 4],
            "an unreachable server, {on_error:?}"
        );
    }
}

/// An agreement and the rule about its callers, committed together through another
/// replica, decide the next request together, though this replica was told of
/// neither.
#[tokio::test]
async fn a_policy_this_replica_has_not_read_decides_an_attested_caller_whole() {
    let server = answering(verdict(true, None)).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    assert_eq!(
        read(&app, &target, &attending(&target)).await,
        StatusCode::OK,
        "no policy names the agreement yet"
    );
    put_through_another_replica(
        &pool,
        &PolicyPrecondition::Create,
        &bound_policy(&role, "deny", "ATND"),
    )
    .await;
    assert_eq!(
        read(&app, &target, &attending(&target)).await,
        StatusCode::FORBIDDEN
    );
}

/// A policy committed while the attestation is read under the one before it leaves
/// the request undecided, whatever either would say: the caller asks again, and the
/// new policy decides.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a transaction on a raw pool connection, outside any request"
)]
async fn a_request_two_policy_versions_would_judge_is_asked_again() {
    let server = answering(verdict(true, None)).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    let first = put_through_another_replica(
        &pool,
        &PolicyPrecondition::Create,
        &bound_policy(&role, "deny", "RESP"),
    )
    .await;

    // The attested patient is looked up in `ehr` after the first policy is confirmed.
    let mut held = pool.begin().await.expect("a transaction");
    sqlx::query("LOCK TABLE clinical.ehr IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *held)
        .await
        .expect("the EHR index is held");
    let asked = tokio::spawn({
        let (app, target) = (app.clone(), target.clone());
        async move { read(&app, &target, &attending(&target)).await }
    });
    testkit::lock_waits::queued(&pool, 1)
        .await
        .expect("every write waits on the hold");
    put_through_another_replica(
        &pool,
        &PolicyPrecondition::Replace(first),
        &bound_policy(&role, "deny", "ATND"),
    )
    .await;
    held.rollback().await.expect("the EHR index is given back");

    assert_eq!(
        asked.await.expect("the request answers"),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        read(&app, &target, &attending(&target)).await,
        StatusCode::FORBIDDEN,
        "the new policy decides the next request"
    );
}

/// The status a partner attending [`PATIENT`] gets for committing the summary its
/// agreement allows, directly and in a CONTRIBUTION, under a rule that denies the
/// care role `ATND` every write, with the terminology server answering `answer`;
/// and how many versions the record then holds.
async fn committed_by_an_attending(answer: ResponseTemplate) -> ([StatusCode; 2], i64) {
    const WRITE: &str = "patient/composition-*.c";
    let server = answering(answer).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let writer = agreement()
        .also("read_scope", WRITE)
        .text("template", "International Patient Summary");
    let (_db, pool, svc, app) = Box::pin(serve_under(false, Some(terminology), writer)).await;
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("the template uploads");
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    let mut body = bound_policy(&role, "deny", "ATND");
    body["rules"][0]["operations"] = json!([coded(TERMINOLOGY_ID_ACCESS, "write")]);
    commit_while_known(&pool, &svc, &body).await;

    let attested = json!({ "system": PARTICIPATION, "code": "ATND" });
    let mut claims = claims_in_role(&target, Some(PATIENT), 600, Some(attested));
    claims["scope"] = json!(format!("{READ} {WRITE}"));
    let credential = common::bearer(&claims);
    assert_eq!(
        read(&app, &target, &credential).await,
        StatusCode::OK,
        "no rule turns a read on the role"
    );
    let mut summary = common::ips_canonical_composition();
    summary["context"]["health_care_facility"] = json!({
        "_type": "PARTY_IDENTIFIED", "name": "Remote clinic",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": "Registry",
                          "id": "urn:oid:2.999.7" }] });
    let audit = json!({ "change_type": coded("openehr", "249"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Remote" } });
    let contribution = json!({ "audit": audit,
        "versions": [{ "data": summary, "commit_audit": audit,
            "lifecycle_state": coded("openehr", "532") }] });
    let mut told = [StatusCode::IM_A_TEAPOT; 2];
    let bodies = [("composition", &summary), ("contribution", &contribution)];
    for (slot, (resource, body)) in told.iter_mut().zip(bodies) {
        let request = common::req("POST", format!("{BASE}/ehr/{target}/{resource}"))
            .auth(&credential)
            .json(body.to_string())
            .build();
        *slot = common::send_body(&app, request).await.0;
    }
    let held = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.version WHERE ehr_id = $1 AND kind = 'COMPOSITION'",
    )
    .bind(uuid::Uuid::parse_str(&target).expect("a UUID"))
    .fetch_one(&pool)
    .await
    .expect("the versions count");
    (told, held)
}

/// A write that turns on a role nobody could check commits nothing, directly or in
/// a CONTRIBUTION; a role judged wrong or right is decided as it is.
#[tokio::test]
async fn a_write_that_turns_on_an_unchecked_role_commits_nothing() {
    let ([direct, contributed], held) =
        Box::pin(committed_by_an_attending(ResponseTemplate::new(500))).await;
    assert_eq!(direct, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(contributed, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(held, 0, "nothing is stored");

    let ([direct, contributed], held) =
        Box::pin(committed_by_an_attending(verdict(true, None))).await;
    assert_eq!(direct, StatusCode::FORBIDDEN, "the denied role");
    assert_eq!(contributed, StatusCode::FORBIDDEN, "the denied role");
    assert_eq!(held, 0, "nothing is stored");

    let ([direct, _], held) = Box::pin(committed_by_an_attending(verdict(false, None))).await;
    assert_eq!(direct, StatusCode::CREATED, "a wrong role is PART");
    assert!(held >= 1, "the summary is stored");
}

/// The `503` names no role, no code system and no value set, and the log says
/// that the terminology server could not decide without the credential's content.
#[tokio::test]
async fn an_unchecked_attested_role_is_named_to_nobody() {
    let server = answering(ResponseTemplate::new(500)).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit_while_known(&pool, &svc, &bound_policy(&role, "permit", "ATND")).await;
    let request = common::req("GET", format!("{BASE}/ehr/{target}"))
        .auth(&attending(&target))
        .accept("application/json")
        .prefer_representation();
    let capture = crate::party_binding_http::Capture::default();
    let lines = Arc::clone(&capture.0);
    let (status, answer) = {
        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(capture));
        common::send_body(&app, request.build()).await
    };
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    let lines = lines.lock().expect("the captured lines").clone();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("the terminology server could not decide a code")),
        "the operator reads why: {lines:?}"
    );
    for said in lines.iter().chain([&answer]) {
        for hidden in ["ATND", PARTICIPATION, CARE_ROLE_VS, PATIENT, ASSERTION] {
            assert!(!said.contains(hidden), "{hidden} was named: {said}");
        }
    }
}

/// With the terminology server out of reach, a caller whose credential attests
/// no care role is decided as before: `PART` where it attests a treatment
/// context, and no relationship where it attests none or the policy does not
/// name its agreement.
#[tokio::test]
async fn a_caller_without_an_attested_role_never_meets_the_terminology_server() {
    let server = answering(ResponseTemplate::new(500)).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit_while_known(&pool, &svc, &bound_policy(&role, "permit", "PART")).await;
    for (case, credential, expected) in [
        (
            "a context with no role",
            token(&target, Some(PATIENT), 600),
            StatusCode::OK,
        ),
        ("no context", token(&target, None, 0), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(read(&app, &target, &credential).await, expected, "{case}");
    }

    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let other = uuid::Uuid::now_v7().to_string();
    commit_while_known(&pool, &svc, &bound_policy(&other, "permit", "ATND")).await;
    assert_eq!(
        read(&app, &target, &attending(&target)).await,
        StatusCode::FORBIDDEN,
        "an agreement the policy does not name"
    );
    let asked = server.received_requests().await.expect("recorded requests");
    assert!(
        asked.is_empty(),
        "the terminology server was asked: {asked:?}"
    );
}

/// A role nobody could check leaves an access no rule on roles decides as it
/// was, an ordinary read and one no terminology server can be asked about alike,
/// and the access log names the role as unknown.
#[tokio::test]
async fn an_unchecked_attested_role_no_rule_names_admits_and_is_logged_as_unknown() {
    let server = answering(ResponseTemplate::new(500)).await;
    let terminology = terminology_at(&server.uri(), OnError::Accept);
    let (_db, pool, svc, app) = Box::pin(serve_asking(false, Some(terminology))).await;
    let target = patient_ehr(&svc, PATIENT).await;
    let role = agreement_role(&pool).await;
    commit_while_known(&pool, &svc, &bound_policy(&role, "deny", "RESP")).await;
    assert_eq!(
        read(&app, &target, &attending(&target)).await,
        StatusCode::OK
    );
    let named = treatment_ground(&pool, &target).await["care"]["role"].clone();
    assert_eq!(named["value"], "unknown", "{named}");
    assert_eq!(named["defining_code"]["code_string"], "253", "{named}");
    assert_eq!(
        named["defining_code"]["terminology_id"]["value"], "openehr",
        "{named}"
    );
}
