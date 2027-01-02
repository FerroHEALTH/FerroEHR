// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A verified external person or organisation of a `federation` issuer is
//! admitted only within the federation agreement its partner holds in the CDR
//! for its accessor (#5101, #5440), driven through the assembled router over
//! a real `FerroEhrService` on a real `PostgreSQL` 18.
//!
//! Its reads are `patient/` scopes, confined to the token's launch-context EHR
//! (SMART on openEHR `master07` §Context Selection and `master08-scopes.adoc`
//! §Resource Scopes); it is an access-service caller by its kind, so an
//! opted-out EHR reads as absent to it (EHDS Art. 10(1)), and only a person
//! agreement with `opt_out_override` reaches one under an emergency purpose
//! (Art. 10(2)). What an external caller may do is our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::terminology::config::{OnError, TerminologyServerConfig};
use ferroehr::service::terminology::fhir::FhirTerminologyProvider;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::config::Retention;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use ferrohealth_smart::assurance::{AssuranceLevel, AssuranceSection};
use ferrohealth_smart::config::{AuthSection, IssuerEntry};
use ferrohealth_smart::federation::{FederationSection, Field, Mapping, Source};
use ferrohealth_smart::kind::IssuerKind;
use ferrohealth_smart::sender::proof::DpopSection;
use ferrohealth_smart::sender::{ClientCertificate, SenderConstraint};
use http::StatusCode;
use serde_json::{Value, json};
use stub_server::MockServer;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::agreement_parties::{Accessor, Terms};
use crate::common::{self, BASE};

/// The `federation` issuer.
/// The "eHDSI `PurposeOfUse`" code system of eHDSI SAML Profile 10.0.0 §2.3,
/// as a contact point writes it under `extensions.ihe_iua`.
const PURPOSE_OF_USE_SYSTEM: &str = "urn:uuid:3bc18518-d305-46c2-a8d6-94bd59856e9e";

const FEDERATION: &str = "https://federation.example";
/// This node's audience at that issuer.
const AUDIENCE: &str = "ferroehr-federation";
/// The read an agreement admits.
const READ: &str = "patient/composition-*.r";
/// The header the default audit configuration reads the declared purpose from.
const PURPOSE: &str = "x-purpose-of-use";
/// The organisation statement's `authorization_details` type.
const ORGANISATION_ACCESS: &str = "organisation-access";
/// The claim the issuer carries its consent decision reference in.
const CONSENT_CLAIM: &str = "consent_ref";
/// The organisation statement's member carrying a chained request's
/// correlation id.
const CORRELATION_MEMBER: &str = "correlation_id";
/// The claim the issuer carries the type of a professional's facility in.
const FACILITY_CLAIM: &str = "facility_type";
/// The claim of a Nuts RFC021 §6 introspection response holding its
/// Verifiable Presentations.
const PRESENTATIONS: &str = "vps";
/// The credential type the deployment declares user-authenticated.
const EMPLOYEE_CREDENTIAL: &str = "NutsEmployeeCredential";

/// The `[auth.issuer.<name>.federation]` table of [`FEDERATION`]: IHE IUA claims, the
/// country and issuing authority beside them, the consent decision
/// reference, and the organisation statement with its correlation id.
fn federation_table() -> FederationSection {
    FederationSection {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(FEDERATION),
        contact_point: Some(false),
        mapping: Some(Mapping::Iua),
        fields: BTreeMap::from([
            (
                Field::ProfessionalCountryCode,
                vec![Source::Claim("extensions.ihe_iua.country".to_owned())],
            ),
            (
                Field::ProfessionalIssuingAuthorityName,
                vec![Source::Claim(
                    "extensions.ihe_iua.issuing_authority".to_owned(),
                )],
            ),
            (
                Field::ProviderIssuingAuthorityName,
                vec![Source::Constant("Registry".to_owned())],
            ),
            (
                Field::ConsentReference,
                vec![Source::Claim(CONSENT_CLAIM.to_owned())],
            ),
            (
                Field::CorrelationId,
                vec![Source::AuthorizationDetails(CORRELATION_MEMBER.to_owned())],
            ),
            (
                Field::ProviderFacilityType,
                vec![Source::Claim(FACILITY_CLAIM.to_owned())],
            ),
        ]),
        countries: vec!["DE".to_owned()],
        issuing_authorities: vec!["Registry".to_owned()],
        provider_identifier_prefixes: vec!["urn:oid:2.999".to_owned()],
        attests_authorization_details: true,
        authorization_details_type: Some(ORGANISATION_ACCESS.to_owned()),
        organisation_types: vec![ORGANISATION_ACCESS.to_owned()],
        presentations_claim: Some(PRESENTATIONS.to_owned()),
        user_credential_types: vec![EMPLOYEE_CREDENTIAL.to_owned()],
        ..FederationSection::default()
    }
}

/// An agreement of [`FEDERATION`]'s partner for `accessor`, reading [`READ`].
fn agreement(accessor: Accessor) -> Terms {
    let terms = Terms::new(accessor, FEDERATION)
        .text("agreement_name", "Regional exchange")
        .text("agreement_version", "1")
        .text("gdpr_art_6_1", "e")
        .text("gdpr_art_9_2", "h")
        .text("read_scope", READ);
    if accessor == Accessor::Organisation {
        terms.text("access_class", "automated")
    } else {
        terms
    }
}

/// The clients the partner of `issuer` carries: every client the tokens
/// below name.
fn clients(issuer: &str) -> Vec<&'static str> {
    if issuer == CONTACT_POINT {
        vec!["ncpeh-b"]
    } else {
        vec![
            "remote-portal",
            "remote-system",
            "did:web:requester.example",
        ]
    }
}

/// The router trusting [`FEDERATION`] with its partner holding `agreements`,
/// with `TREAT`, `ETREAT` and `EXAMINATION` agreed purposes; returns it with
/// its service.
async fn serve(agreements: Vec<Terms>) -> (testkit::TestDb, Arc<FerroEhrService>, Router) {
    Box::pin(serve_also(agreements, None)).await
}

/// [`serve`], also trusting `issuer` with its `[auth.issuer.<name>.federation]` table and
/// the `[auth.dpop]` table a sender-constrained issuer needs.
async fn serve_also(
    agreements: Vec<Terms>,
    issuer: Option<(IssuerEntry, FederationSection, DpopSection)>,
) -> (testkit::TestDb, Arc<FerroEhrService>, Router) {
    Box::pin(serve_observed(agreements, issuer, Observability::default())).await
}

/// [`serve_also`] under `observability`.
async fn serve_observed(
    agreements: Vec<Terms>,
    issuer: Option<(IssuerEntry, FederationSection, DpopSection)>,
    observability: Observability,
) -> (testkit::TestDb, Arc<FerroEhrService>, Router) {
    let (db, pool) = common::migrated_pool().await;
    let audit = AuditConfig {
        purpose_codes: vec![
            "TREAT".to_owned(),
            "ETREAT".to_owned(),
            "EXAMINATION".to_owned(),
        ],
        ..common::local_audit()
    };
    let (sender, _handle): (_, AuditHandle) = start(audit, None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
            .with_audit(sender)
            .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone())),
    );
    let mut entries = vec![IssuerEntry {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(FEDERATION),
        kind: Some(IssuerKind::Federation),
        audience: vec![AUDIENCE.to_owned()],
        jwks_file: common::jwks_file().display().to_string(),
        // NOTE: the 2026/2099 Annex levels a domestic federation requires of
        // a professional's authentication.
        assurance: Some(AssuranceSection {
            levels: BTreeMap::from([("high".to_owned(), AssuranceLevel::High)]),
            ..AssuranceSection::default()
        }),
        federation: Some(federation_table()),
        ..IssuerEntry::default()
    }];
    let mut dpop = None;
    if let Some((entry, table, proof)) = issuer {
        entries.push(IssuerEntry {
            federation: Some(table),
            ..entry
        });
        dpop = Some(proof);
    }
    let mut auth = common::auth(AuthSection {
        issuer: common::named(entries),
        dpop,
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
    crate::agreement_parties::commit_all(&svc, &agreements, clients).await;
    let mut config = AppConfig {
        auth,
        ..common::api_config(true)
    };
    config.public_root = Some(
        ferroehr::config::server::PublicRoot::new("https://ehr.example", "")
            .expect("a public root"),
    );
    // NOTE: our own design (#6117), a caller rate is judged on a clock held still, so no
    // admitted request's duration refills the allowance the next one is judged against.
    config.rate_clock = ferroehr_rest::config::RateClock::still();
    let app = common::build_full(config, Arc::clone(&svc), None, observability).await;
    (db, svc, app)
}

/// A token of [`FEDERATION`] carrying `claims`.
fn token(claims: &Value) -> String {
    let exp = jiff::Timestamp::now().as_second() + 3600;
    let mut all = json!({ "iss": FEDERATION, "aud": AUDIENCE, "exp": exp, "scope": READ });
    if let (Some(all), Some(claims)) = (all.as_object_mut(), claims.as_object()) {
        all.extend(claims.clone());
    }
    common::bearer(&all)
}

/// A professional's token in the launch context of `ehr`, with `extra` claims.
fn professional(ehr: Option<&str>, extra: &Value) -> String {
    let mut claims = json!({
        "sub": "hp-remote-1",
        "acr": "high",
        "client_id": "remote-portal",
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
    if let Some(ehr) = ehr {
        claims["ehrId"] = json!(ehr);
    }
    if let (Some(claims), Some(extra)) = (claims.as_object_mut(), extra.as_object()) {
        claims.extend(extra.clone());
    }
    token(&claims)
}

/// The organisation's token in the launch context of `ehr`.
fn organisation(ehr: &str) -> String {
    token(&json!({
        "sub": "remote-system",
        "client_id": "remote-system",
        "ehrId": ehr,
        "authorization_details": [{ "type": ORGANISATION_ACCESS, "locations": [AUDIENCE] }],
    }))
}

/// Creates an EHR; returns its id.
async fn ehr(svc: &FerroEhrService) -> EhrId {
    Box::pin(svc.create_ehr_meta(WriteRequest::new(None)))
        .await
        .map(|(id, _)| id)
        .expect("an EHR")
}

/// Reads the EHR `ehr` as `credential`, declaring `purpose`.
async fn read(app: &Router, ehr: &str, credential: &str, purpose: Option<&str>) -> StatusCode {
    let mut request = common::req("GET", format!("{BASE}/ehr/{ehr}"))
        .auth(credential)
        .accept("application/json");
    if let Some(purpose) = purpose {
        request = request.header(PURPOSE, purpose);
    }
    if purpose == Some("ETREAT") {
        request = request.header(common::REASON_HEADER, "Collapsed%20abroad");
    }
    common::send_body(app, request.build()).await.0
}

#[tokio::test]
async fn an_external_person_reads_its_token_bound_patient_within_its_agreement() {
    let (_db, svc, app) = serve(vec![agreement(Accessor::Person)]).await;
    let mine = ehr(&svc).await.to_string();
    let other = ehr(&svc).await.to_string();
    assert_eq!(
        read(&app, &mine, &professional(Some(&mine), &json!({})), None).await,
        StatusCode::OK
    );
    assert_eq!(
        read(&app, &other, &professional(Some(&mine), &json!({})), None).await,
        StatusCode::FORBIDDEN,
        "another EHR than the token's"
    );
    assert_eq!(
        read(&app, &mine, &professional(None, &json!({})), None).await,
        StatusCode::FORBIDDEN,
        "a token without a bound patient"
    );
    // A scope beyond the agreement's reads refuses the token.
    for scope in [
        format!("{READ} patient/composition-*.c"),
        format!("{READ} user/composition-*.r"),
        format!("{READ} __ferroehr.platform"),
    ] {
        let credential = professional(Some(&mine), &json!({ "scope": scope }));
        assert_eq!(
            read(&app, &mine, &credential, None).await,
            StatusCode::FORBIDDEN,
            "{scope}"
        );
    }
    // A federation token's roles grant nothing, the administrator's least of all.
    let admin = professional(Some(&mine), &json!({ "roles": ["ADMIN"] }));
    let (status, body) = common::send_body(
        &app,
        common::req("GET", common::full("/admin/ehr-access"))
            .auth(&admin)
            .accept("application/json")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn an_external_caller_is_admitted_only_under_its_accessors_agreement() {
    let (_db, svc, persons) = serve(vec![agreement(Accessor::Person)]).await;
    let target = ehr(&svc).await.to_string();
    assert_eq!(
        read(&persons, &target, &organisation(&target), None).await,
        StatusCode::FORBIDDEN,
        "an organisation under a person agreement"
    );
    let (_db, svc, organisations) = serve(vec![agreement(Accessor::Organisation)]).await;
    let target = ehr(&svc).await.to_string();
    assert_eq!(
        read(
            &organisations,
            &target,
            &professional(Some(&target), &json!({})),
            None
        )
        .await,
        StatusCode::FORBIDDEN,
        "a person under an organisation agreement"
    );
    assert_eq!(
        read(&organisations, &target, &organisation(&target), None).await,
        StatusCode::OK,
        "the organisation reads under its own agreement"
    );
    let (_db, svc, none) = serve(Vec::new()).await;
    let target = ehr(&svc).await.to_string();
    assert_eq!(
        read(
            &none,
            &target,
            &professional(Some(&target), &json!({})),
            None
        )
        .await,
        StatusCode::FORBIDDEN,
        "no agreement"
    );
}

#[tokio::test]
async fn a_consent_conditioned_read_without_a_decision_reference_is_refused() {
    let conditioned = agreement(Accessor::Person).text("consent", "local");
    let (_db, svc, app) = serve(vec![conditioned]).await;
    let target = ehr(&svc).await.to_string();
    assert_eq!(
        read(
            &app,
            &target,
            &professional(Some(&target), &json!({})),
            None
        )
        .await,
        StatusCode::FORBIDDEN
    );
}

/// A consent-conditioned read refused for its missing decision reference is
/// recorded through the gated refusal path as a failed user authentication
/// (DICOM PS3.15 §A.5.1 `EventID` 110114) charged to the verified
/// professional (Wabvpz Art. 15a(1) for the condition; the record is our own
/// design, #5007). The read's own operation record (110110) is in the trail
/// beside it, and the chainer may link either first.
#[tokio::test]
async fn a_consent_conditioned_read_without_a_decision_reference_is_recorded() {
    let conditioned = agreement(Accessor::Person).text("consent", "local");
    let (db, svc, app) = serve(vec![conditioned]).await;
    let target = ehr(&svc).await.to_string();
    let refused = professional(Some(&target), &json!({}));
    assert_eq!(
        read(&app, &target, &refused, None).await,
        StatusCode::FORBIDDEN
    );
    let pool = db.pool();
    for _ in 0..50 {
        let recorded: Vec<(String, String)> = sqlx::query_as(
            "SELECT event_code, issuer FROM audit.access_trail \
             WHERE principal = 'hp-remote-1' AND summary IS NULL ORDER BY event_code",
        )
        .fetch_all(&pool)
        .await
        .expect("query");
        if recorded.len() >= 2 {
            assert_eq!(
                recorded,
                [
                    ("110110".to_owned(), FEDERATION.to_owned()),
                    ("110114".to_owned(), FEDERATION.to_owned()),
                ]
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the refused read was not recorded");
}

/// The access evaluator refuses a consent-conditioned read that names no
/// consent decision with `refused-consent-reference-missing`, the code its
/// answer and its access-log entry carry (#5614).
#[tokio::test]
async fn a_consent_conditioned_read_without_a_decision_reference_is_refused_with_its_code() {
    let conditioned = agreement(Accessor::Person).text("consent", "local");
    let (db, svc, app) = serve(vec![conditioned]).await;
    let subject = serde_json::from_str(&common::subject_status("remote-patient"))
        .ok()
        .and_then(|status| openehr_its::json::from_canonical_value(&status).ok())
        .expect("an EHR_STATUS");
    let (target, _) = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(subject))))
        .await
        .expect("an EHR");
    let target = target.to_string();
    for route in [
        format!("{BASE}/ehr/{target}"),
        format!(
            "{BASE}/ehr?subject_id=remote-patient&subject_namespace={}",
            common::TEST_SUBJECTS
        ),
    ] {
        let (status, body) = common::send_body(
            &app,
            common::req("GET", route.clone())
                .auth(&professional(Some(&target), &json!({})))
                .accept("application/json")
                .prefer_representation()
                .build(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}: {body}");
        let problem: Value = serde_json::from_str(&body).expect("a problem body");
        assert_eq!(
            problem["refusal"],
            json!("refused-consent-reference-missing"),
            "{route}: {body}"
        );
    }
    let refused = crate::access_log_http::entries(&db.pool(), 1, |stored| {
        stored.result.as_deref() == Some("refused")
    })
    .await;
    let entry: Value = serde_json::from_str(&refused[0].content).expect("a canonical entry");
    assert_eq!(
        entry["outcome"]["reason"]["defining_code"]["code_string"],
        "refused-consent-reference-missing",
        "{entry}"
    );
}

#[tokio::test]
async fn a_consent_conditioned_read_carrying_its_decision_reference_is_served_and_recorded() {
    let conditioned = agreement(Accessor::Person).text("consent", "local");
    let (db, svc, app) = serve(vec![conditioned]).await;
    let target = ehr(&svc).await.to_string();
    let reference = "https://consent.example/fhir/Consent/c-1";
    let carrying = professional(Some(&target), &json!({ CONSENT_CLAIM: reference }));
    assert_eq!(read(&app, &target, &carrying, None).await, StatusCode::OK);
    // The reference confines nothing by itself: the token's patient grant
    // still holds it to the launch-context EHR.
    let other = ehr(&svc).await.to_string();
    assert_eq!(
        read(&app, &other, &carrying, None).await,
        StatusCode::FORBIDDEN,
        "another EHR than the token's"
    );
    let coded = professional(Some(&target), &json!({ CONSENT_CLAIM: [reference] }));
    assert_eq!(
        read(&app, &target, &coded, None).await,
        StatusCode::UNAUTHORIZED,
        "a reference is one string: a coded one refuses the token"
    );
    let pool = db.pool();
    for _ in 0..50 {
        let recorded: Option<String> = sqlx::query_scalar(
            "SELECT external_fields -> 'consent.reference' ->> 0 FROM audit.access_trail \
             WHERE operation = 'ehr_get_by_id' AND binding = 'external'",
        )
        .fetch_optional(&pool)
        .await
        .expect("query")
        .flatten();
        if let Some(recorded) = recorded {
            assert_eq!(recorded, reference);
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("no external record was stored");
}

#[tokio::test]
async fn an_opted_out_ehr_reads_as_absent_to_every_external_caller() {
    let overriding = agreement(Accessor::Person).overriding();
    let (_db, svc, app) = serve(vec![overriding, agreement(Accessor::Organisation)]).await;
    let emergency = common::justification(&["ETREAT"], true, &["professional", "access_service"]);
    common::commit_justified_policy(&svc, std::slice::from_ref(&emergency), &json!({})).await;
    let target = ehr(&svc).await;
    common::commit_access_settings(
        &svc,
        target,
        common::directive_settings(&[common::access_directive("opt_out", &[])]),
    )
    .await;
    let target = target.to_string();
    let person = professional(Some(&target), &json!({}));
    assert_eq!(
        read(&app, &target, &person, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(&app, &target, &organisation(&target), None).await,
        StatusCode::NOT_FOUND
    );
    // The emergency justification, with a reason, overrides the opt-out for the person alone.
    assert_eq!(
        read(&app, &target, &person, Some("ETREAT")).await,
        StatusCode::OK
    );
    assert_eq!(
        read(&app, &target, &organisation(&target), Some("ETREAT")).await,
        StatusCode::NOT_FOUND
    );
    // Without opt_out_override the person stays refused.
    let (_db, svc, strict) = serve(vec![agreement(Accessor::Person)]).await;
    common::commit_justified_policy(&svc, &[emergency], &json!({})).await;
    let target = ehr(&svc).await;
    common::commit_access_settings(
        &svc,
        target,
        common::directive_settings(&[common::access_directive("opt_out", &[])]),
    )
    .await;
    let target = target.to_string();
    let person = professional(Some(&target), &json!({}));
    assert_eq!(
        read(&strict, &target, &person, Some("ETREAT")).await,
        StatusCode::NOT_FOUND
    );
}

/// The `(binding, acting_mode, agreement name, provider id)` of the stored
/// `ehr_get_by_id` record whose binding is `binding`, waiting for the drain.
async fn stored(pool: &sqlx::PgPool, binding: &str) -> (String, String, String, Option<String>) {
    for _ in 0..50 {
        let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT binding, acting_mode, agreement ->> 'name', provider ->> 'id' \
             FROM audit.access_trail WHERE operation = 'ehr_get_by_id' AND binding = $1",
        )
        .bind(binding)
        .fetch_optional(pool)
        .await
        .expect("query");
        if let Some(row) = row {
            return row;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("no {binding} record was stored");
}

#[tokio::test]
async fn every_external_record_carries_its_binding_agreement_and_provider() {
    let (db, svc, app) = serve(vec![
        agreement(Accessor::Person),
        agreement(Accessor::Organisation),
    ])
    .await;
    let target = ehr(&svc).await.to_string();
    let person = professional(Some(&target), &json!({}));
    assert_eq!(read(&app, &target, &person, None).await, StatusCode::OK);
    assert_eq!(
        read(&app, &target, &organisation(&target), None).await,
        StatusCode::OK
    );
    let pool = db.pool();
    assert_eq!(
        stored(&pool, "external").await,
        (
            "external".to_owned(),
            "external".to_owned(),
            "Regional exchange".to_owned(),
            Some("urn:oid:2.999.7".to_owned())
        )
    );
    let (_, mode, name, _) = stored(&pool, "organisation").await;
    assert_eq!(
        (mode.as_str(), name.as_str()),
        ("external", "Regional exchange")
    );
}

/// The correlation id the requester set.
const CORRELATION: &str = "5f0c6a1e-correlation-1";

/// A `chained` organisation agreement whose requester keeps its log 30 years.
fn chained() -> Terms {
    agreement(Accessor::Organisation)
        .text("access_class", "chained")
        .text("requester_log_retention", "P30Y")
}

/// The organisation's token in the launch context of `ehr`, its statement
/// attesting `correlation`.
fn chained_organisation(ehr: &str, correlation: Option<&str>) -> String {
    let mut statement = json!({ "type": ORGANISATION_ACCESS, "locations": [AUDIENCE] });
    if let Some(id) = correlation {
        statement[CORRELATION_MEMBER] = json!(id);
    }
    token(&json!({
        "sub": "remote-system",
        "client_id": "remote-system",
        "ehrId": ehr,
        "authorization_details": [statement],
    }))
}

#[tokio::test]
async fn a_chained_organisation_request_is_served_only_with_an_attested_correlation_id() {
    let (db, svc, app) = serve(vec![chained()]).await;
    let target = ehr(&svc).await.to_string();
    let bare = chained_organisation(&target, None);
    assert_eq!(
        read(&app, &target, &bare, None).await,
        StatusCode::FORBIDDEN,
        "no correlation id"
    );
    crate::party_binding_http::refusal_rows(&db.pool(), "refused-correlation-missing", 1).await;
    // A request header never stands in for the attested member.
    for header in [
        "x-correlation-id",
        "correlation-id",
        "x-request-id",
        "traceparent",
    ] {
        let request = common::req("GET", format!("{BASE}/ehr/{target}"))
            .auth(&bare)
            .accept("application/json")
            .header(
                header,
                "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            )
            .build();
        assert_eq!(
            common::send_body(&app, request).await.0,
            StatusCode::FORBIDDEN,
            "{header}"
        );
    }
    let attested = chained_organisation(&target, Some(CORRELATION));
    assert_eq!(read(&app, &target, &attested, None).await, StatusCode::OK);
    let pool = db.pool();
    stored(&pool, "organisation").await;
    let recorded: String = sqlx::query_scalar(
        "SELECT agreement::text FROM audit.access_trail \
         WHERE operation = 'ehr_get_by_id' AND binding = 'organisation'",
    )
    .fetch_one(&pool)
    .await
    .expect("query");
    let recorded: Value = serde_json::from_str(&recorded).expect("JSON");
    assert_eq!(
        recorded,
        json!({
            "name": "Regional exchange",
            "version": "1",
            "legal_ground": "GDPR Art. 6(1)(e), Art. 9(2)(h)",
            "accessor": "organisation",
            "access_class": "chained",
            "correlation_id": CORRELATION,
            "correlation_source": "authorization_details:correlation_id",
        })
    );
}

/// `agreement(accessor)` admitting each caller two requests at once and one
/// a second after.
fn limited(accessor: Accessor) -> Terms {
    agreement(accessor).rate(1, 2)
}

/// Reads the EHR `ehr` as `credential` over a connection that presented
/// `certificate`; returns the status and whether a `Retry-After` came back.
async fn read_over(
    app: &Router,
    ehr: &str,
    credential: &str,
    certificate: Option<&ClientCertificate>,
) -> (StatusCode, bool) {
    let mut request = common::req("GET", format!("{BASE}/ehr/{ehr}"))
        .auth(credential)
        .accept("application/json")
        .build();
    if let Some(certificate) = certificate {
        request.extensions_mut().insert(certificate.clone());
    }
    let (status, headers, _) = common::send(app, request).await;
    (status, headers.contains_key(http::header::RETRY_AFTER))
}

#[tokio::test]
async fn an_external_caller_above_its_caller_rate_is_refused_before_any_patient_lookup() {
    let (db, svc, app) = serve(vec![
        limited(Accessor::Person),
        agreement(Accessor::Organisation),
    ])
    .await;
    let target = ehr(&svc).await.to_string();
    let person = professional(Some(&target), &json!({}));
    for _ in 0..2 {
        assert_eq!(
            read_over(&app, &target, &person, None).await,
            (StatusCode::OK, false)
        );
    }
    // An EHR this node does not hold answers `429`, never the `404` a lookup gives.
    let unknown = uuid::Uuid::now_v7().to_string();
    let elsewhere = professional(Some(&unknown), &json!({}));
    assert_eq!(
        read_over(&app, &unknown, &elsewhere, None).await,
        (StatusCode::TOO_MANY_REQUESTS, true)
    );
    // Another accessor under its own agreement is not held to the person's rate.
    assert_eq!(
        read(&app, &target, &organisation(&target), None).await,
        StatusCode::OK
    );
    // The refusal goes into the caller's summary record, never a record of its own.
    let pool = db.pool();
    stored(&pool, "organisation").await;
    let own: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_trail WHERE binding_detail -> 'refusal' IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .expect("query");
    assert_eq!(own, 0);
}

/// NCPeH-A's authorization server, a MyHealth@EU contact point.
const CONTACT_POINT: &str = "https://ncpeh-a.example";

/// The contact point's issuer table, its `[auth.issuer.<name>.federation]` table with the
/// eHDSI mapping, and the `[auth.dpop]` table its sender constraint needs.
fn contact_point() -> (IssuerEntry, FederationSection, DpopSection) {
    let entry = IssuerEntry {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(CONTACT_POINT),
        kind: Some(IssuerKind::Federation),
        audience: vec![AUDIENCE.to_owned()],
        jwks_file: common::jwks_file().display().to_string(),
        sender_constraint: SenderConstraint::Required,
        ..IssuerEntry::default()
    };
    let table = FederationSection {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(CONTACT_POINT),
        contact_point: Some(true),
        mapping: Some(Mapping::Ehdsi),
        fields: BTreeMap::from([
            (
                Field::ProfessionalCountryCode,
                vec![Source::Constant("BE".to_owned())],
            ),
            (
                Field::ProfessionalIssuingAuthorityName,
                vec![Source::Constant("NCP-B Belgium".to_owned())],
            ),
        ]),
        countries: vec!["BE".to_owned()],
        ..FederationSection::default()
    };
    let dpop = DpopSection::default();
    (entry, table, dpop)
}

/// A contact-point token bound to `certificate`: eHDSI SAML Profile 10.0.0
/// §2.3's mandatory attributes with the assertion and TRC windows.
fn contact_point_token(certificate: &ClientCertificate) -> String {
    let now = jiff::Timestamp::now().as_second();
    common::bearer(&json!({
        "iss": CONTACT_POINT, "sub": "hp-nameid", "client_id": "ncpeh-b", "aud": AUDIENCE,
        "exp": now + 600, "scope": "patient/*.rs",
        "cnf": { "x5t#S256": certificate.thumbprint() },
        "extensions": { "ihe_iua": {
            "subject_name": "Synthetic Doctor",
            "subject_organization_id": "urn:oid:1.2.3.4",
            "subject_role": [{ "system": "urn:oid:2.16.840.1.113883.2.9.6.2.7", "code": "221" }],
            "purpose_of_use": [{
                "system": PURPOSE_OF_USE_SYSTEM,
                "code": "TREATMENT"
            }],
            "home_community_id": "urn:oid:1.2.3",
            "person_id": "synthetic-patient^^^&1.2.3&ISO"
        } },
        "ehdsi": {
            "professional": {
                "hp_identifier": "CN=Synthetic Doctor,O=Hospital,C=BE",
                "authentication_method": ferrohealth_smart::federation::contact::AUTHENTICATION_CLASSES[4]
            },
            "provider": { "facility_type": "Hospital" },
            "point_of_care": "Synthetic Hospital",
            "assertion": {
                "issuer": "https://ncp-b.example",
                "id": "urn:uuid:ida-1",
                "name_id_format": "urn:oasis:names:tc:SAML:1.1:nameid-format:X509SubjectName",
                "not_before": now - 60,
                "not_on_or_after": now + 3600
            },
            "trc": { "id": "urn:uuid:trc-1", "not_before": now - 60, "not_on_or_after": now + 3600 }
        }
    }))
}

#[tokio::test]
async fn a_contact_point_caller_above_its_caller_rate_is_refused_too() {
    let mut professional_agreement = limited(Accessor::Person)
        .text("read_scope", "patient/*.rs")
        .text("ehdsi_service", "patient_summary");
    professional_agreement.issuer = CONTACT_POINT.to_owned();
    let (_db, svc, app) = Box::pin(serve_also(
        vec![professional_agreement],
        Some(contact_point()),
    ))
    .await;
    let target = ehr(&svc).await.to_string();
    let certificate = ClientCertificate::from_der(b"synthetic client certificate DER");
    let token = contact_point_token(&certificate);
    for _ in 0..2 {
        let (status, _) = read_over(&app, &target, &token, Some(&certificate)).await;
        assert!(
            status != StatusCode::UNAUTHORIZED && status != StatusCode::TOO_MANY_REQUESTS,
            "the contact point is admitted within its rate: {status}"
        );
    }
    assert_eq!(
        read_over(&app, &target, &token, Some(&certificate)).await,
        (StatusCode::TOO_MANY_REQUESTS, true)
    );
}

/// An external caller refused for want of an agreement, or for a scope its
/// agreement does not read, is recorded under the code naming which (#5140).
#[tokio::test]
async fn an_external_caller_outside_its_agreement_is_recorded_with_its_code() {
    let (db, svc, none) = serve(Vec::new()).await;
    let target = ehr(&svc).await.to_string();
    let credential = professional(Some(&target), &json!({}));
    assert_eq!(
        read(&none, &target, &credential, None).await,
        StatusCode::FORBIDDEN
    );
    crate::party_binding_http::refusal_rows(&db.pool(), "refused-no-agreement", 1).await;

    let (db, svc, persons) = serve(vec![agreement(Accessor::Person)]).await;
    let target = ehr(&svc).await.to_string();
    let beyond = professional(
        Some(&target),
        &json!({ "scope": format!("{READ} patient/composition-*.c") }),
    );
    assert_eq!(
        read(&persons, &target, &beyond, None).await,
        StatusCode::FORBIDDEN
    );
    crate::party_binding_http::refusal_rows(&db.pool(), "refused-scope-beyond-agreement", 1).await;
}

/// A verified external person's write records the professional under
/// `"<country_code>:<issuing_authority_name>"` and the vouching login, and is
/// refused with `422` unless its facility names the token's provider (#5097).
#[tokio::test]
async fn an_external_persons_write_records_its_committer_and_names_its_provider() {
    let write = "patient/composition-*.c";
    let writer = agreement(Accessor::Person)
        .also("read_scope", write)
        .text("template", "International Patient Summary");
    let (_db, svc, app) = serve(vec![writer]).await;
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("upload the IPS template");
    let target = ehr(&svc).await.to_string();
    let credential = professional(
        Some(&target),
        &json!({ "scope": format!("{READ} {write}") }),
    );
    let post = |body: Value| {
        common::req("POST", format!("{BASE}/ehr/{target}/composition"))
            .auth(&credential)
            .json(body.to_string())
            .prefer_representation()
            .build()
    };
    let (status, body) = common::send_body(&app, post(common::ips_canonical_composition())).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("health_care_facility"), "{body}");

    let mut composition = common::ips_canonical_composition();
    composition["context"]["health_care_facility"] = json!({
        "_type": "PARTY_IDENTIFIED", "name": "Remote clinic",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": "Registry",
                          "id": "urn:oid:2.999.7" }] });
    let (status, body) = common::send_body(&app, post(composition)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, version) = common::send_json(
        &app,
        common::req(
            "GET",
            format!(
                "{BASE}/ehr/{target}/versioned_composition/{}/version",
                serde_json::from_str::<Value>(&body).expect("the composition")["uid"]["value"]
                    .as_str()
                    .and_then(|uid| uid.split("::").next())
                    .expect("the composition uid")
            ),
        )
        .auth(&credential)
        .accept("application/json")
        .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{version}");
    assert_eq!(
        version["commit_audit"]["committer"],
        json!({ "_type": "PARTY_IDENTIFIED", "name": "Dr Remote", "identifiers": [
            { "_type": "DV_IDENTIFIER", "issuer": "DE:Registry", "id": "hp-1",
              "type": "hp_identifier" },
            { "_type": "DV_IDENTIFIER", "issuer": FEDERATION, "id": "hp-remote-1",
              "type": "oauth2" } ] })
    );
}

/// The agreement is the contract with the partner and the controller's rules
/// are the controller's own limits: a deny rule for the access services
/// refuses a template the agreement lets an external person write, because a
/// deny overrides (#5621).
#[tokio::test]
async fn a_controller_rule_refuses_a_template_the_agreement_allows() {
    use openehr_rm::draft::access_control::terminology::{
        TERMINOLOGY_ID_ACCESS, TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
    };
    let write = "patient/composition-*.c";
    let writer = agreement(Accessor::Person)
        .also("read_scope", write)
        .text("template", "International Patient Summary");
    let (_db, svc, app) = serve(vec![writer]).await;
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("upload the IPS template");
    let in_terminology = |terminology: &str, code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                    "code_string": code } })
    };
    let term = |code: &str| in_terminology(TERMINOLOGY_ID_ACCESS, code);
    let provision = |code: &str| in_terminology(TERMINOLOGY_ID_CONSENT_PROVISION_TYPE, code);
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
        "rules": [{ "_type": "ACCESS_DIRECTIVE",
            "name": { "_type": "DV_TEXT", "value": "No summaries from partners" },
            "archetype_node_id": "id15", "kind": term("controller_rule"), "effect": provision("deny"),
            "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term("access_service") }],
            "operations": [term("write")],
            "data": [{ "_type": "ACCESS_DATA_SCOPE",
                       "templates": ["International Patient Summary"] }],
            "emergency_override": false }]
    });
    svc.put_access_policy(
        &ferroehr::service::admin::access_policy::PolicyPrecondition::Create,
        &policy,
    )
    .await
    .expect("the policy commits");
    svc.read_access_policy().await.expect("the policy reads");
    let target = ehr(&svc).await.to_string();
    let credential = professional(
        Some(&target),
        &json!({ "scope": format!("{READ} {write}") }),
    );
    let mut composition = common::ips_canonical_composition();
    composition["context"]["health_care_facility"] = json!({
        "_type": "PARTY_IDENTIFIED", "name": "Remote clinic",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": "Registry",
                          "id": "urn:oid:2.999.7" }] });
    let (status, body) = common::send_body(
        &app,
        common::req("POST", format!("{BASE}/ehr/{target}/composition"))
            .auth(&credential)
            .json(composition.to_string())
            .prefer_representation()
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("refused-policy-denied"), "{body}");
}

/// The synthetic terminologies the exchange rules below name.
const ROLE_SYSTEM: &str = "urn:example:professional-roles";
const TYPE_SYSTEM: &str = "urn:example:organisation-types";
const LAW: &str = "urn:example:law";

/// A coded value of `terminology`.
fn coded_in(terminology: &str, code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
}

/// The value set the exchange policy binds its organisation types to.
const TYPE_VALUE_SET: &str = "http://terminology.example/ValueSet/organisation-types";

/// A terminology server whose [`TYPE_VALUE_SET`] holds the codes of
/// [`TYPE_SYSTEM`] a rule below names.
async fn organisation_types() -> MockServer {
    let server = MockServer::start().await;
    for code in ["HOSPITAL", "GP"] {
        Mock::given(method("POST"))
            .and(path("/ValueSet/$validate-code"))
            .and(body_string_contains(format!(
                r#""name":"url","valueUri":"{TYPE_VALUE_SET}""#
            )))
            .and(body_string_contains(format!(
                r#""name":"code","valueCode":"{code}""#
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "resourceType": "Parameters",
                "parameter": [{ "name": "result", "valueBoolean": true }]
            })))
            .mount(&server)
            .await;
    }
    server
}

/// Commits the controller's `ACCESS_POLICY` with `rules`, binding its
/// organisation types to [`TYPE_VALUE_SET`], through a replica over `db` that
/// checks them on a terminology server, then reads it on `svc`.
async fn commit_rules(db: &testkit::TestDb, svc: &FerroEhrService, rules: &Value) {
    use openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_ACCESS;
    let archetype = "openEHR-EHR-ACCESS_POLICY.controller.v1";
    let policy = json!({
        "_type": "ACCESS_POLICY",
        "name": { "_type": "DV_TEXT", "value": "Exchange access policy" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "controller": { "_type": "PARTY_REF", "namespace": "demographic", "type": "ORGANISATION",
            "id": { "_type": "HIER_OBJECT_ID", "value": "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7" } },
        "care_relationship_required": false,
        "purpose_required": false,
        "rules": rules,
        "value_sets": [{ "_type": "ACCESS_VALUE_SET",
            "binding": coded_in(TERMINOLOGY_ID_ACCESS, "organisation_type"),
            "value_set": { "_type": "DV_URI", "value": TYPE_VALUE_SET } }]
    });
    let server = organisation_types().await;
    let cfg = TerminologyServerConfig {
        endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(server.uri()),
            timeout: ferrohealth_config::units::Duration::from_millis(800),
            ..ferrohealth_smart::config::endpoint::EndpointSection::default()
        },
        on_error: OnError::Refuse,
    };
    let terminology = FhirTerminologyProvider::new(&cfg).expect("the terminology client builds");
    let writer = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_terminology_server(Arc::new(terminology));
    writer
        .put_access_policy(
            &ferroehr::service::admin::access_policy::PolicyPrecondition::Create,
            &policy,
        )
        .await
        .expect("the policy commits");
    svc.read_access_policy().await.expect("the policy reads");
}

/// One controller rule of `effect` with `extra` members.
fn exchange_rule(effect: &str, extra: &Value) -> Value {
    use openehr_rm::draft::access_control::terminology::{
        TERMINOLOGY_ID_ACCESS, TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
    };
    let mut rule = json!({ "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": "Exchange rule" },
        "archetype_node_id": "id15",
        "kind": coded_in(TERMINOLOGY_ID_ACCESS, "controller_rule"),
        "effect": coded_in(TERMINOLOGY_ID_CONSENT_PROVISION_TYPE, effect),
        "emergency_override": false });
    if let (Some(rule), Some(extra)) = (rule.as_object_mut(), extra.as_object()) {
        rule.extend(extra.clone());
    }
    rule
}

/// An exchange of care providers only, as a controller states it: no
/// occupational physician, no medical examination, and no organisation but a
/// hospital or a general practice, each resting on a provision of the
/// synthetic law (#5691).
fn exchange_rules() -> Value {
    use openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_ACCESS;
    let access_service = || {
        json!({ "_type": "ACCESS_ACTOR_SCOPE",
                "caller_kind": coded_in(TERMINOLOGY_ID_ACCESS, "access_service") })
    };
    json!([
        exchange_rule(
            "deny",
            &json!({
            "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
                "caller_kind": coded_in(TERMINOLOGY_ID_ACCESS, "access_service"),
                "role": coded_in(ROLE_SYSTEM, "OCCUPATIONAL") }],
            "legal_grounds": [coded_in(LAW, "exchange-2")] })
        ),
        exchange_rule(
            "deny",
            &json!({
            "applies_to": [access_service()],
            "purposes": [coded_in("HL7_ActReason", "EXAMINATION")],
            "legal_grounds": [coded_in(LAW, "exchange-2")] })
        ),
        exchange_rule(
            "deny",
            &json!({
            "applies_to": [access_service()],
            "legal_grounds": [coded_in(LAW, "exchange-1")],
            "exceptions": [exchange_rule("permit", &json!({ "applies_to": [
                { "_type": "ACCESS_ACTOR_SCOPE",
                  "organisation_type": coded_in(TYPE_SYSTEM, "HOSPITAL") },
                { "_type": "ACCESS_ACTOR_SCOPE",
                  "organisation_type": coded_in(TYPE_SYSTEM, "GP") }] }))] })
        ),
    ])
}

/// A professional's token in the launch context of `ehr` attesting the role
/// `role` and, when given, its facility's type `facility`.
fn attesting(ehr: &str, role: &str, facility: Option<&str>) -> String {
    let mut claims = json!({
        "sub": "hp-remote-1", "acr": "high", "client_id": "remote-portal", "ehrId": ehr,
        "extensions": { "ihe_iua": {
            "subject_name": "Dr Remote",
            "subject_role": [{ "system": ROLE_SYSTEM, "code": role }],
            "national_provider_identifier": "hp-1",
            "subject_organization_id": "urn:oid:2.999.7",
            "subject_organization": "Remote clinic",
            "country": "DE",
            "issuing_authority": "Registry",
        } },
    });
    if let Some(facility) = facility {
        claims[FACILITY_CLAIM] = json!([{ "system": TYPE_SYSTEM, "code": facility }]);
    }
    token(&claims)
}

/// The problem body of a read of `ehr` with `credential` under `purpose`,
/// asking for the representation.
async fn refused_body(app: &Router, ehr: &str, credential: &str, purpose: Option<&str>) -> Value {
    let mut request = common::req("GET", format!("{BASE}/ehr/{ehr}"))
        .auth(credential)
        .accept("application/json")
        .prefer_representation();
    if let Some(purpose) = purpose {
        request = request.header(PURPOSE, purpose);
    }
    let (status, body) = common::send_body(app, request.build()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    serde_json::from_str(&body).expect("a problem body")
}

/// A controller states an exchange of care providers only as content: an
/// occupational physician, a medical examination, an organisation of no
/// admitted type and one asserting none are each refused at step 5 under
/// `refused-policy-denied` with the provision the rule rests on, and a
/// hospital's physician reads. Every caller declares its purpose, which the
/// examination rule reads. With no such policy the same callers read, so no
/// rule of one country is compiled in (#5691).
#[tokio::test]
async fn an_exchange_of_care_providers_only_is_stated_as_controller_rules() {
    let (db, svc, app) = serve(vec![agreement(Accessor::Person)]).await;
    let target = ehr(&svc).await.to_string();
    let refused = [
        (
            "an occupational physician",
            attesting(&target, "OCCUPATIONAL", Some("HOSPITAL")),
            Some("TREAT"),
            "exchange-2",
        ),
        (
            "a medical examination",
            attesting(&target, "PHYSICIAN", Some("HOSPITAL")),
            Some("EXAMINATION"),
            "exchange-2",
        ),
        (
            "an insurer",
            attesting(&target, "PHYSICIAN", Some("INSURER")),
            Some("TREAT"),
            "exchange-1",
        ),
        (
            "no organisation type",
            attesting(&target, "PHYSICIAN", None),
            Some("TREAT"),
            "exchange-1",
        ),
    ];
    for (_, credential, purpose, _) in &refused {
        assert_eq!(
            read(&app, &target, credential, *purpose).await,
            StatusCode::OK
        );
    }
    commit_rules(&db, &svc, &exchange_rules()).await;
    for (name, credential, purpose, ground) in &refused {
        let body = refused_body(&app, &target, credential, *purpose).await;
        assert_eq!(body["refusal"], "refused-policy-denied", "{name}: {body}");
        assert_eq!(
            body["legal_grounds"],
            json!([{ "terminology": LAW, "code": ground, "value": ground }]),
            "{name}: {body}"
        );
    }
    for (name, credential) in [
        (
            "a hospital's physician",
            attesting(&target, "PHYSICIAN", Some("HOSPITAL")),
        ),
        (
            "a general practice's physician",
            attesting(&target, "PHYSICIAN", Some("GP")),
        ),
    ] {
        assert_eq!(
            read(&app, &target, &credential, Some("TREAT")).await,
            StatusCode::OK,
            "{name}"
        );
    }
}

/// #5011: a Nuts token whose Verifiable Presentations carry no credential of
/// a type the deployment declares user-authenticated is an external
/// organisation (Nuts RFC021 §6). It reads under the issuer's organisation
/// agreement, is recorded as `organisation` with no party, and its `sub`,
/// which names the resource owner, binds nobody.
#[tokio::test]
async fn a_nuts_token_without_a_user_credential_is_an_external_organisation() {
    let (db, svc, app) = serve(vec![agreement(Accessor::Organisation)]).await;
    let target = ehr(&svc).await.to_string();
    let nuts = token(&json!({
        "sub": "did:web:care.example",
        "client_id": "did:web:requester.example",
        "ehrId": target,
        PRESENTATIONS: [{
            "type": ["VerifiablePresentation"],
            "verifiableCredential": [{
                "type": ["VerifiableCredential", "NutsOrganizationCredential"],
                "credentialSubject": { "id": "did:web:requester.example" }
            }]
        }],
    }));
    assert_eq!(read(&app, &target, &nuts, None).await, StatusCode::OK);
    let (binding, mode, _, _) = stored(&db.pool(), "organisation").await;
    assert_eq!(
        (binding.as_str(), mode.as_str()),
        ("organisation", "external")
    );
    let party: Option<Value> = sqlx::query_scalar(
        "SELECT party FROM audit.access_trail \
         WHERE operation = 'ehr_get_by_id' AND binding = 'organisation'",
    )
    .fetch_one(&db.pool())
    .await
    .expect("query");
    assert_eq!(party, None, "the resource owner's sub binds nobody");
}

/// A professional's token whose `ihe_iua` extension is `edit`ed.
fn professional_edited(
    ehr: &str,
    edit: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> String {
    let mut iua = json!({
        "subject_name": "Dr Remote",
        "subject_role": "doctor",
        "national_provider_identifier": "hp-1",
        "subject_organization_id": "urn:oid:2.999.7",
        "subject_organization": "Remote clinic",
        "country": "DE",
        "issuing_authority": "Registry",
    });
    if let Some(iua) = iua.as_object_mut() {
        edit(iua);
    }
    token(&json!({
        "sub": "hp-remote-1", "acr": "high", "client_id": "remote-portal", "ehrId": ehr,
        "extensions": { "ihe_iua": iua },
    }))
}

/// A `federation` token that fits no caller is refused with `401`, and the
/// gate logs its stable reason code, never a value: a token
/// naming neither a professional nor an organisation statement, a
/// professional missing a field, a country outside the issuer's `countries`,
/// and an attribute holding U+202E (#5011).
#[tokio::test]
async fn a_federation_token_that_fits_no_caller_is_refused_naming_why() {
    use tracing_subscriber::layer::SubscriberExt as _;

    let (_db, svc, app) = serve(vec![agreement(Accessor::Person)]).await;
    let target = ehr(&svc).await.to_string();
    let cases = [
        (
            "no professional and no organisation statement",
            token(
                &json!({ "sub": "remote-system", "client_id": "remote-system", "ehrId": target }),
            ),
            "organisation-statement-missing",
        ),
        (
            "a professional without a name",
            professional_edited(&target, |iua| {
                iua.remove("subject_name");
            }),
            "professional-incomplete",
        ),
        (
            "a country outside the issuer's countries",
            professional_edited(&target, |iua| {
                iua.insert("country".to_owned(), json!("FR"));
            }),
            "attribute-out-of-bounds",
        ),
        (
            "a name holding U+202E",
            professional_edited(&target, |iua| {
                iua.insert("subject_name".to_owned(), json!("Dr \u{202e}etomeR"));
            }),
            "attribute-refused",
        ),
    ];
    for (case, credential, reason) in cases {
        let capture = crate::party_binding_http::Capture::default();
        let lines = Arc::clone(&capture.0);
        {
            let _guard =
                tracing::subscriber::set_default(tracing_subscriber::registry().with(capture));
            let status = read(&app, &target, &credential, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}");
        }
        let lines = lines.lock().unwrap().clone();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("a request was refused")
                    && line.contains(&format!("reason={reason}"))),
            "{case}: the reason {reason:?} is logged: {lines:?}"
        );
        for line in &lines {
            assert!(
                !line.contains("etomeR") && !line.contains("\"FR\""),
                "{case}: a claim value was logged: {line}"
            );
        }
    }
}

/// `/management/info` lists every agreement in force, read from the CDR on
/// the request: an agreement committed after the server started is listed
/// with no restart (#5440).
#[tokio::test]
async fn management_info_lists_the_agreements_read_from_the_cdr() {
    use ferroehr::config::management::{AccessLevel, EndpointLevels, ManagementConfig};

    let observability = Observability {
        management: ManagementConfig {
            enabled: true,
            endpoints: EndpointLevels {
                info: AccessLevel::Public,
                ..EndpointLevels::default()
            },
            ..ManagementConfig::default()
        },
        build_info: ferroehr::telemetry::build_info::BuildInfo::for_config(
            &ferroehr::config::FerroEhrConfig::default(),
        ),
        ..Observability::default()
    };
    let (_db, svc, app) = Box::pin(serve_observed(
        vec![agreement(Accessor::Organisation)],
        None,
        observability,
    ))
    .await;
    let info = || async {
        let (status, body) = common::send_json(
            &app,
            common::req("GET", "/management/info")
                .accept("application/json")
                .build(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["binding"]["agreements"].clone()
    };
    let listed = info().await;
    let rows = listed.as_array().expect("a list of agreements");
    assert_eq!(rows.len(), 3, "one per client of the partner: {listed}");
    assert!(
        rows.iter().all(|row| row["issuer"] == FEDERATION
            && row["accessor"] == "organisation"
            && row["name"] == "Regional exchange"
            && row["legal_ground"] == "GDPR Art. 6(1)(e), Art. 9(2)(h)"),
        "{listed}"
    );
    crate::agreement_parties::commit(
        &svc,
        "https://federation.example",
        &["another-portal"],
        &[agreement(Accessor::Person)],
    )
    .await
    .expect("a second partner's agreement commits");
    let listed = info().await;
    assert!(
        listed
            .as_array()
            .expect("a list of agreements")
            .iter()
            .any(|row| row["client_id"] == "another-portal" && row["accessor"] == "person"),
        "{listed}"
    );
}
