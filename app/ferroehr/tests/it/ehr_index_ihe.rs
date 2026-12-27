// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHR index's IHE patient identity source against a stub PIX Manager
//! that answers with the IHE PIXm 3.1.0 IG's own ITI-83 examples
//! (`corpus/ihe-pixm/`), and the provider seam around it.
//!
//! The stub is `wiremock`; the IG answers are read from the vendored package
//! and served verbatim, except where a test puts a UUID in the clinical
//! domain's `targetIdentifier`, because the clinical identifier is the
//! pseudonym `EHR_STATUS` carries (`[privacy] subject_namespaces`). No openEHR
//! spec governs where the cross-reference lives (RM common master04
//! §`PARTY_SELF`): our own design. A subject is resolved through the cohort
//! query that names it, the production path a subject resolution takes.

use ferroehr::service::ehr::object::EhrObject;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use stub_server::MockServer;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use ferroehr::error::ServiceError;
use ferroehr::privacy::PrivacyPolicy;
use ferroehr::privacy::config::PrivacyConfig;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::config::PixmConfig;
use ferroehr::service::ehr_index::ihe::{IdentitySourceError, IheIdentitySource};
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::ehr_index::watch::SourceWatch;
use ferroehr::service::linkage::cohort::CohortQueryRequest;
use ferroehr::service::linkage::cohort::config::CohortConfig;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator;
use ihe_iti::pixm::capabilities::CapabilitiesError;

/// The IG's clinical ("blue") domain, the one the stub answers for.
pub(crate) const CLINICAL: &str = "urn:oid:1.3.6.1.4.1.21367.13.20.3000";
/// The IG's source ("red") domain the subjects are named in.
pub(crate) const RED: &str = "urn:oid:1.3.6.1.4.1.21367.13.20.1000";
/// The IG's red identifier, a synthetic value of the IHE example.
pub(crate) const RED_ID: &str = "IHERED-994";
/// The operation path under the stub's base (PIXm §2:3.83.4.1.2).
pub(crate) const OPERATION: &str = "/Patient/$ihe-pix";
/// The media type of every ITI-83 answer (PIXm §2:3.83.4.2.2).
const FHIR_JSON: &str = "application/fhir+json";

/// One file of the vendored PIXm package, parsed.
fn ig(file: &str) -> Value {
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/ihe-pixm/package")
        .join(file);
    serde_json::from_str(&std::fs::read_to_string(&at).expect("the vendored IG file reads"))
        .expect("the vendored IG file is JSON")
}

/// The IG's red-to-blue answer with `value` in the clinical identifier.
pub(crate) fn red_to_blue(value: &str) -> Value {
    let mut answer = ig("example/Parameters-pixm-response-mohralice-red-to-blue.json");
    let parameters = answer
        .get_mut("parameter")
        .and_then(Value::as_array_mut)
        .expect("parameters");
    for parameter in parameters {
        if parameter.get("name") == Some(&Value::from("targetIdentifier")) {
            let slot = parameter
                .pointer_mut("/valueIdentifier/value")
                .expect("an identifier value");
            *slot = Value::from(value);
        }
    }
    answer
}

pub(crate) fn answer(status: u16, body: &Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_string(), FHIR_JSON)
}

fn config(base: &str) -> PixmConfig {
    PixmConfig {
        endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(base),
            timeout: ferrohealth_config::units::Duration::from_secs(2),
            ..ferrohealth_smart::config::endpoint::EndpointSection::default()
        },
        assigning_authority: CLINICAL.to_owned(),
        ..PixmConfig::default()
    }
}

/// A service whose provider is the identity source at `base`, with the
/// clinical domain declared as the pseudonym namespace.
pub(crate) fn service(db: &testkit::TestDb, base: &str) -> FerroEhrService {
    let policy = PrivacyPolicy::from(&PrivacyConfig {
        subject_namespaces: vec![CLINICAL.to_owned()],
        ..PrivacyConfig::default()
    });
    let source = IheIdentitySource::new(&config(base)).expect("the identity source builds");
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_privacy(Arc::new(policy))
        .with_ehr_index(EhrIndexProvider::Ihe(Arc::new(source)))
}

pub(crate) fn red_subject() -> SubjectRef {
    SubjectRef::person(RED_ID, RED)
}

/// The EHR ids a cohort naming `subject` resolves to, as its AQL projects
/// them, through the cohort query the `POST /query/cohort` route makes; a
/// refused resolution is the refusal.
async fn resolved(svc: &FerroEhrService, subject: SubjectRef) -> Result<Vec<String>, ServiceError> {
    let outcome = svc
        .execute_cohort_query(CohortQueryRequest {
            aql: "SELECT e/ehr_id/value FROM EHR e".to_owned(),
            subjects: vec![subject],
            ..CohortQueryRequest::default()
        })
        .await
        .map_err(ServiceError::from)?;
    Ok(outcome
        .query
        .result_set
        .to_value()
        .unwrap()
        .get("rows")
        .and_then(Value::as_array)
        .map_or_default(|rows| {
            rows.iter()
                .filter_map(|row| row.get(0).and_then(Value::as_str).map(str::to_owned))
                .collect()
        }))
}

/// Subject cohorts on, nothing suppressed.
fn subject_cohorts() -> CohortConfig {
    CohortConfig {
        small_cell_threshold: 0,
        subjects: true,
        ..CohortConfig::default()
    }
}

/// A subject named in another domain is found through the identifier the
/// clinical domain holds for it, on the EHR whose `EHR_STATUS` carries it.
#[tokio::test]
async fn a_subject_is_resolved_through_the_pix_manager() {
    let pix = MockServer::start().await;
    let pseudonym = Uuid::now_v7().to_string();
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(answer(200, &red_to_blue(&pseudonym)))
        .mount(&pix)
        .await;
    let db = testkit::db().await.expect("testkit database");
    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());

    assert!(
        resolved(&svc, red_subject())
            .await
            .expect("the cohort runs")
            .is_empty(),
        "no EHR carries the pseudonym yet"
    );
    let ehr =
        crate::fixtures::create_ehr_subject(&svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;

    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("the status reads");
    assert_eq!(
        stored.pointer("/subject/external_ref/namespace"),
        Some(&Value::from(CLINICAL)),
        "EHR_STATUS names the clinical domain"
    );
    assert_eq!(
        stored.pointer("/subject/external_ref/id/value"),
        Some(&Value::from(pseudonym.as_str())),
        "EHR_STATUS carries the pseudonym, never the red id"
    );
    let found = resolved(&svc, red_subject())
        .await
        .expect("the cohort runs");
    assert_eq!(found, vec![ehr.to_string()]);

    let requests = pix.received_requests().await.expect("recorded");
    assert!(
        requests
            .iter()
            .all(|request| !request.url.as_str().contains(RED_ID)),
        "the POST form keeps the identifier out of every URL"
    );
}

/// Asserts that the EHRs of both identifiers of an answer are found, the second
/// one stated with the `Identifier.use` `stated`.
async fn finds_the_ehr_of_both(stated: Option<&str>) {
    let pix = MockServer::start().await;
    let ids = [Uuid::now_v7().to_string(), Uuid::now_v7().to_string()];
    let mut both = red_to_blue(&ids[0]);
    let second = red_to_blue(&ids[1]);
    let named =
        |parameter: &&Value| parameter.get("name") == Some(&Value::from("targetIdentifier"));
    let mut second = second["parameter"]
        .as_array()
        .and_then(|parameters| parameters.iter().find(named))
        .cloned()
        .expect("a target identifier");
    if let Some(stated) = stated {
        second["valueIdentifier"]["use"] = Value::from(stated);
    }
    both["parameter"]
        .as_array_mut()
        .expect("parameters")
        .push(second);
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(answer(200, &both))
        .mount(&pix)
        .await;
    let db = testkit::db().await.expect("testkit database");
    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());
    let mut ehrs = Vec::new();
    for id in &ids {
        let subject = SubjectRef::person(id, CLINICAL);
        let ehr = crate::fixtures::create_ehr_subject(&svc, &subject).await;
        ehrs.push(ehr.to_string());
    }
    let mut found = resolved(&svc, red_subject())
        .await
        .expect("the cohort runs");
    found.sort();
    ehrs.sort();
    assert_eq!(found, ehrs, "the second stated as {stated:?}");
}

/// A patient merged at the source has two identifiers in the clinical domain,
/// and the EHR of each is the patient's (PIXm 3.1.0 §2:3.83.4.2.2.1, #8330).
#[tokio::test]
async fn every_clinical_identifier_the_source_answers_finds_its_ehr() {
    finds_the_ehr_of_both(None).await;
}

/// A PIX Manager may tell the identifier of a merged patient apart with FHIR R4
/// `Identifier.use` `old`, as `FerroPIX` does. The record kept under it is the
/// patient's all the same.
#[tokio::test]
async fn an_identifier_stated_as_old_finds_its_ehr() {
    finds_the_ehr_of_both(Some("old")).await;
}

/// The IG's not-found answer is an answer: no EHR.
#[tokio::test]
async fn an_unknown_subject_has_no_ehr() {
    let pix = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(answer(
            404,
            &ig("example/OperationOutcome-pixm-response-error-not-found.json"),
        ))
        .mount(&pix)
        .await;
    let db = testkit::db().await.expect("testkit database");
    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());

    let found = resolved(&svc, red_subject())
        .await
        .expect("the cohort runs");
    assert_eq!(found, Vec::<String>::new(), "no EHR for an unknown subject");
}

/// The IG's example identifier is no pseudonym, so the source answering it
/// for the clinical domain is refused rather than matched.
#[tokio::test]
async fn a_clinical_identifier_that_is_no_pseudonym_is_refused() {
    let pix = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(answer(
            200,
            &ig("example/Parameters-pixm-response-mohralice-red-to-blue.json"),
        ))
        .mount(&pix)
        .await;
    let db = testkit::db().await.expect("testkit database");
    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());

    let refused = resolved(&svc, red_subject())
        .await
        .expect_err("IHEBLUE-994 is no pseudonym");
    assert!(matches!(&refused, ServiceError::Fault(_)), "{refused:?}");
    assert!(refused.message().contains("no pseudonym"), "{refused}");
}

/// An identity source that fails is an error, never an answer from the
/// `EHR_STATUS` columns, even when an EHR carries the subject verbatim.
#[tokio::test]
async fn a_failing_source_never_falls_back_to_the_ehr_status_subject() {
    let pix = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(ResponseTemplate::new(503))
        .mount(&pix)
        .await;
    let db = testkit::db().await.expect("testkit database");
    // The verbatim subject is stored on an EHR, so a fallback would find it.
    let local = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_ehr_index(EhrIndexProvider::Local);
    crate::fixtures::create_ehr_subject(&local, &red_subject()).await;

    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());
    let refused = resolved(&svc, red_subject())
        .await
        .expect_err("the source failed");
    assert!(matches!(&refused, ServiceError::Fault(_)), "{refused:?}");
}

/// A service with no provider refuses every subject-scoped call, naming both
/// choices.
#[tokio::test]
async fn a_service_without_a_provider_refuses_naming_both_choices() {
    let db = testkit::db().await.expect("testkit database");
    let bare = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(subject_cohorts());
    let refused = resolved(&bare, red_subject())
        .await
        .expect_err("no provider installed");
    assert!(
        refused.message().contains("subject_index = \"local\""),
        "{refused}"
    );
    assert!(refused.message().contains("[pixm] url"), "{refused}");
}

/// The boot check reads the PIX Manager's `CapabilityStatement`; a refusal and
/// a body that is none are each the error they are.
#[tokio::test]
async fn the_probe_reads_the_capability_statement() {
    let pix = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/metadata"))
        .respond_with(answer(
            200,
            &ig("CapabilityStatement-IHE.PIXm.Manager.json"),
        ))
        .mount(&pix)
        .await;
    IheIdentitySource::new(&config(&pix.uri()))
        .expect("builds")
        .probe()
        .await
        .expect("a PIX Manager answers its capabilities");

    let refusing = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&refusing)
        .await;
    let error = IheIdentitySource::new(&config(&refusing.uri()))
        .expect("builds")
        .probe()
        .await
        .expect_err("a 500 is no capability statement");
    assert!(
        matches!(
            error,
            IdentitySourceError::Capabilities(CapabilitiesError::Refused { .. })
        ),
        "{error:?}"
    );

    let other = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(answer(200, &red_to_blue("x")))
        .mount(&other)
        .await;
    let error = IheIdentitySource::new(&config(&other.uri()))
        .expect("builds")
        .probe()
        .await
        .expect_err("a Parameters body is no capability statement");
    assert!(
        matches!(
            error,
            IdentitySourceError::Capabilities(CapabilitiesError::NotAFhirServer(_))
        ),
        "{error:?}"
    );
}

/// A source that is down closes no record (#8336): the server's boot check
/// passes and reports it, a record is written and read, only the request that
/// names a patient of another domain is refused, and that one is answered once
/// the source is back.
#[tokio::test]
async fn a_source_that_is_down_closes_no_record() {
    let pix = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(503))
        .mount(&pix)
        .await;
    let down = Arc::new(IheIdentitySource::new(&config(&pix.uri())).expect("builds"));
    let reported = EhrIndexProvider::Ihe(Arc::clone(&down))
        .watched()
        .await
        .expect("a source that is down does not refuse the start")
        .expect("an identity source has an indicator");
    assert_eq!(reported.check().await.state(), State::Degraded);

    let db = testkit::db().await.expect("testkit database");
    let svc = service(&db, &pix.uri()).with_cohort(subject_cohorts());
    let pseudonym = Uuid::now_v7().to_string();
    let ehr =
        crate::fixtures::create_ehr_subject(&svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;
    svc.ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the record reads while the source is down");
    let refused = resolved(&svc, red_subject())
        .await
        .expect_err("the source is down");
    assert!(
        refused.message().contains("patient identity source failed"),
        "{refused}"
    );

    pix.reset().await;
    Mock::given(method("GET"))
        .and(path("/metadata"))
        .respond_with(answer(
            200,
            &ig("CapabilityStatement-IHE.PIXm.Manager.json"),
        ))
        .mount(&pix)
        .await;
    Mock::given(method("POST"))
        .and(path(OPERATION))
        .respond_with(answer(200, &red_to_blue(&pseudonym)))
        .mount(&pix)
        .await;
    let (watch, health) = SourceWatch::new(down);
    assert_eq!(
        health.check().await.state(),
        State::Degraded,
        "a source nobody asked yet is not said to answer"
    );
    watch.look().await.expect("the source is back");
    assert_eq!(health.check().await.state(), State::Up);
    assert_eq!(
        resolved(&svc, red_subject())
            .await
            .expect("the cohort runs"),
        vec![ehr.to_string()]
    );
}

/// What waiting does not mend refuses the start: a refused client and a base
/// URL that is no FHIR server. An address nobody listens on is an outage.
#[tokio::test]
async fn a_wrong_source_refuses_the_start() {
    for wrong in [
        ResponseTemplate::new(401),
        ResponseTemplate::new(404),
        answer(200, &red_to_blue("x")),
    ] {
        let pix = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(wrong)
            .mount(&pix)
            .await;
        let source = IheIdentitySource::new(&config(&pix.uri())).expect("builds");
        let refused = EhrIndexProvider::Ihe(Arc::new(source))
            .watched()
            .await
            .expect_err("a wrong source refuses the start");
        assert!(!refused.may_pass(), "{refused:?}");
    }

    let unheard = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port");
    let source = IheIdentitySource::new(&config(&format!("http://{unheard}"))).expect("builds");
    assert!(
        source.probe().await.expect_err("nobody listens").may_pass(),
        "a connection that fails is an outage"
    );
}

/// A PIX Manager behind a private CA that publishes no revocation service is
/// reached with `[pixm.tls] trust_roots_without_revocation_file` naming that
/// CA, beside the platform roots, and not without it.
#[tokio::test]
async fn a_private_ca_is_trusted_through_the_tls_roots() {
    let body = serde_json::to_string(&ig("CapabilityStatement-IHE.PIXm.Manager.json"))
        .expect("serializes");
    let server = testkit::https::HttpsServer::answering(FHIR_JSON, body)
        .await
        .expect("the HTTPS stub starts");

    let mut trusting = config(&server.base_url);
    trusting.endpoint.tls.trust_roots_without_revocation_file = Some(server.ca_file.clone());
    IheIdentitySource::new(&trusting)
        .expect("builds with the test CA")
        .probe()
        .await
        .expect("the test CA is trusted");

    let mut platform = config(&server.base_url);
    // NOTE: macOS Security.framework, the platform verifier spends about 0.6 s refusing an
    // unknown CA (#6996), so this probe keeps the endpoint's own default timeout.
    platform.endpoint.timeout =
        ferrohealth_smart::config::endpoint::EndpointSection::default().timeout;
    let error = IheIdentitySource::new(&platform)
        .expect("builds")
        .probe()
        .await
        .expect_err("the platform roots do not hold the test CA");
    assert!(
        matches!(
            error,
            IdentitySourceError::Capabilities(CapabilitiesError::Transport(_))
        ),
        "{error:?}"
    );

    let mut missing = config(&server.base_url);
    missing.endpoint.tls.trust_roots_without_revocation_file =
        Some(server.ca_file.with_extension("absent"));
    assert!(matches!(
        IheIdentitySource::new(&missing),
        Err(IdentitySourceError::Endpoint(
            ferrohealth_smart::client::outbound::OutboundError::Config { .. }
        ))
    ));
}
