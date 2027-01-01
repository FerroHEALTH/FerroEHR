// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The MyHealth@EU contact-point route at the data holder (#5102), driven
//! through the assembled router over a real `FerroEhrService` on a real
//! `PostgreSQL` 18, every request sender-constrained to a client certificate.
//!
//! A contact point's caller reaches patient data only for the patient of its
//! treatment relationship confirmation, resolved through the EHR index; every
//! other EHR gets one `404` `trc-patient-mismatch` answer carrying the
//! service's `*_NOT_FOUND` code (eHDSI XCA Profile 8.0.1 §4.2.1, §4.2.2), and
//! it discards a dispensation of its own point of care within the agreement's
//! window (MyHealth@EU Requirements Catalogue 10.0.0, requirement 07.04). The
//! agreement is the contact point partner's, committed to the CDR (#5440).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::system_log::config::Retention;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use ferrohealth_smart::config::{AuthSection, IssuerEntry};
use ferrohealth_smart::federation::{FederationSection, Field, Mapping, Source};
use ferrohealth_smart::kind::IssuerKind;
use ferrohealth_smart::sender::proof::DpopSection;
use ferrohealth_smart::sender::{ClientCertificate, SenderConstraint};
use http::StatusCode;
use openehr_rm::prelude::EhrStatus;
use serde_json::{Value, json};

use crate::agreement_parties::{Accessor, Terms};
use crate::common::{self, BASE};

/// NCPeH-A's authorization server, a MyHealth@EU contact point.
/// The "eHDSI `PurposeOfUse`" code system of eHDSI SAML Profile 10.0.0 §2.3,
/// as a contact point writes it under `extensions.ihe_iua`.
const PURPOSE_OF_USE_SYSTEM: &str = "urn:uuid:3bc18518-d305-46c2-a8d6-94bd59856e9e";

const CONTACT_POINT: &str = "https://ncpeh-a.example";
/// This node's audience at the contact point.
const AUDIENCE: &str = "ferroehr-contact-point";

/// The assigning authority of the TRC patients.
const NAMESPACE: &str = "urn:oid:2.999.1";
/// The point of care the contact point's tokens name.
pub(crate) const PROVIDER: &str = "urn:oid:1.2.3.4";
/// The issuing authority the contact point's table maps for the provider.
const AUTHORITY: &str = "NCP-A Registry";
/// The dispensation template.
const DISPENSATION: &str = "International Patient Summary";
/// The issuer of the HP Identity Assertion, NCP-B.
const IDA_ISSUER: &str = "https://ncp-b.example";
/// The format of the HP Identity Assertion's `NameID`.
const NAME_ID_FORMAT: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:X509SubjectName";
/// The HP Identity Assertion's `NameID`.
const NAME_ID: &str = "CN=Synthetic Pharmacist,O=Pharmacy,C=BE";
/// The scopes a contact point's caller holds.
const SCOPE: &str = "patient/composition-*.crud";

/// The certificate every token is bound to.
fn certificate() -> ClientCertificate {
    ClientCertificate::from_der(b"synthetic client certificate DER")
}

/// The contact point's person agreement for ePrescription, reading and
/// writing the dispensation, with a discard within `hours`.
pub(crate) fn eprescription(hours: u32) -> Terms {
    Terms::new(Accessor::Person, CONTACT_POINT)
        .text("read_scope", SCOPE)
        .text("template", DISPENSATION)
        .discard_window(&format!("PT{hours}H"))
        .text("ehdsi_service", "eprescription")
}

/// The router trusting the contact point, whose partner holds `agreement`: a
/// sender-constrained `federation` issuer with the eHDSI mapping, its table
/// mapping the professional's country and authority and the provider's
/// authority, over the local EHR index, with the dispensation template held.
async fn serve(agreement: Terms) -> (testkit::TestDb, Arc<FerroEhrService>, Router) {
    let (db, pool) = common::migrated_pool().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_ehr_index(EhrIndexProvider::Local);
    let (svc, app) = serve_over(agreement, &pool, svc).await;
    (db, svc, app)
}

/// [`serve`] over `svc`, the service on `pool`.
pub(crate) async fn serve_over(
    agreement: Terms,
    pool: &sqlx::PgPool,
    svc: FerroEhrService,
) -> (Arc<FerroEhrService>, Router) {
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        svc.with_audit(sender)
            .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone())),
    );
    let constant = |value: &str| vec![Source::Constant(value.to_owned())];
    let mut auth = common::auth(AuthSection {
        issuer: common::named([IssuerEntry {
            issuer: ferrohealth_secret::secret_url::SecretUrl::new(CONTACT_POINT),
            kind: Some(IssuerKind::Federation),
            audience: vec![AUDIENCE.to_owned()],
            jwks_file: common::jwks_file().display().to_string(),
            sender_constraint: SenderConstraint::Required,
            federation: Some(FederationSection {
                issuer: ferrohealth_secret::secret_url::SecretUrl::new(CONTACT_POINT),
                contact_point: Some(true),
                mapping: Some(Mapping::Ehdsi),
                fields: BTreeMap::from([
                    (Field::ProfessionalCountryCode, constant("BE")),
                    (
                        Field::ProfessionalIssuingAuthorityName,
                        constant("NCP-B Belgium"),
                    ),
                    (Field::ProviderIssuingAuthorityName, constant(AUTHORITY)),
                ]),
                countries: vec!["BE".to_owned()],
                ..FederationSection::default()
            }),
            ..IssuerEntry::default()
        }]),
        dpop: Some(DpopSection::default()),
        ..AuthSection::default()
    });
    auth.shared.enabled = true;
    svc.grants()
        .set_ceiling(crate::agreement_parties::ceiling());
    svc.grants()
        .set_federation(ferroehr::config::federation::trust(
            &auth.shared,
            &[],
            Retention::Forever,
        ));
    crate::agreement_parties::commit(&svc, CONTACT_POINT, &["ncpeh-b"], &[agreement])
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
    let app = common::build_full(config, Arc::clone(&svc), None, Observability::default()).await;
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("upload the IPS template");
    (svc, app)
}

/// Creates the EHR whose `EHR_STATUS` names `id` under [`NAMESPACE`].
async fn patient_ehr(svc: &FerroEhrService, id: &str) -> String {
    ehr_naming(svc, NAMESPACE, id).await
}

/// Creates the EHR whose `EHR_STATUS` names `id` under `namespace`.
pub(crate) async fn ehr_naming(svc: &FerroEhrService, namespace: &str, id: &str) -> String {
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": { "_type": "PARTY_SELF", "external_ref": {
            "_type": "PARTY_REF", "namespace": namespace, "type": "PERSON",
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

/// A contact-point token bound to [`certificate`], its `ehdsi` claims
/// carrying the TRC patient `patient` of [`NAMESPACE`] and the point of care `provider`,
/// with `extra` merged into the `professional` claims.
fn token(patient: Option<&str>, provider: &str, extra: &Value) -> String {
    token_for((NAMESPACE, patient), provider, extra)
}

/// [`token`] for a TRC patient of the assigning authority `authority`.
pub(crate) fn token_for(
    (authority, patient): (&str, Option<&str>),
    provider: &str,
    extra: &Value,
) -> String {
    let now = jiff::Timestamp::now().as_second();
    let mut professional = json!({
        "hp_identifier": NAME_ID,
        "authentication_method": ferrohealth_smart::federation::contact::AUTHENTICATION_CLASSES[4]
    });
    if let (Some(professional), Some(extra)) = (professional.as_object_mut(), extra.as_object()) {
        professional.extend(extra.clone());
    }
    let mut iua = json!({
        "subject_name": "Synthetic Pharmacist",
        "subject_organization_id": provider,
        "subject_role": [{ "system": "urn:oid:2.16.840.1.113883.2.9.6.2.7", "code": "2262" }],
        "purpose_of_use": [{
            "system": PURPOSE_OF_USE_SYSTEM,
            "code": "TREATMENT"
        }],
        "home_community_id": "urn:oid:1.2.3"
    });
    if let Some(patient) = patient {
        iua["person_id"] = json!(format!("{authority}|{patient}"));
    }
    let ehdsi = json!({
        "professional": professional,
        "provider": { "facility_type": "Pharmacy" },
        "point_of_care": "Synthetic Pharmacy",
        "assertion": {
            "issuer": IDA_ISSUER,
            "id": "urn:uuid:ida-1",
            "name_id_format": NAME_ID_FORMAT,
            "not_before": now - 60,
            "not_on_or_after": now + 3600
        },
        "trc": { "id": "urn:uuid:trc-1", "not_before": now - 60, "not_on_or_after": now + 3600 },
        "message_id": "urn:uuid:msg-1"
    });
    common::bearer(&json!({
        "iss": CONTACT_POINT, "sub": "hp-nameid", "client_id": "ncpeh-b", "aud": AUDIENCE,
        "exp": now + 600, "scope": SCOPE,
        "cnf": { "x5t#S256": certificate().thumbprint() },
        "extensions": { "ihe_iua": iua },
        "ehdsi": ehdsi
    }))
}

/// Sends `method` on `path` under the API base as `credential` over the
/// bound connection, with `body`; the status and the body.
pub(crate) async fn send(
    app: &Router,
    method: &str,
    path: &str,
    credential: &str,
    body: Option<&Value>,
) -> (StatusCode, String) {
    let mut request = common::req(method, format!("{BASE}{path}"))
        .auth(credential)
        .accept("application/json");
    if let Some(body) = body {
        request = request.json(body.to_string()).prefer_representation();
    }
    let mut request = request.build();
    request.extensions_mut().insert(certificate());
    common::send_body(app, request).await
}

/// The dispensation, recorded at `identifiers`.
fn dispensation(identifiers: &[(&str, &str)]) -> Value {
    let mut composition = common::ips_canonical_composition();
    let identifiers: Vec<Value> = identifiers
        .iter()
        .map(|(issuer, id)| json!({ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id }))
        .collect();
    composition["context"]["health_care_facility"] = json!({
        "_type": "PARTY_IDENTIFIED", "name": "Synthetic Pharmacy", "identifiers": identifiers });
    composition
}

/// The point of care of a dispensation at `provider`: its identifier under
/// the authority, and the eHDSI `organization-id`.
fn point_of_care(provider: &str) -> Vec<(&'static str, &str)> {
    vec![
        (AUTHORITY, provider),
        (
            ferroehr::versioning::committer::external::ORGANIZATION_ID_ISSUER,
            provider,
        ),
    ]
}

/// Commits a dispensation at `identifiers` into `ehr` as `credential`; the
/// status and the version id it answered, or its body.
async fn dispense(
    app: &Router,
    ehr: &str,
    credential: &str,
    identifiers: &[(&str, &str)],
) -> (StatusCode, String) {
    let (status, body) = send(
        app,
        "POST",
        &format!("/ehr/{ehr}/composition"),
        credential,
        Some(&dispensation(identifiers)),
    )
    .await;
    let version = serde_json::from_str::<Value>(&body).ok().and_then(|c| {
        c.pointer("/uid/value")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    (status, version.unwrap_or(body))
}

#[tokio::test]
async fn a_contact_point_reads_only_the_ehr_of_its_trc_patient() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let theirs = patient_ehr(&svc, "SYNTHETIC-2").await;
    let subjectless = Box::pin(svc.create_ehr_meta(WriteRequest::new(None)))
        .await
        .map(|(id, _)| id.to_string())
        .expect("an EHR naming no patient");
    let unknown = "0190e6c4-0000-7000-8000-000000000000";
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Another patient's EHR and an EHR this server does not hold answer alike.
    let (status, other) = send(&app, "GET", &format!("/ehr/{theirs}"), &credential, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{other}");
    assert!(other.contains("trc-patient-mismatch"), "{other}");
    assert!(other.contains("ERROR_EP_NOT_FOUND"), "{other}");
    let (status, absent) = send(&app, "GET", &format!("/ehr/{unknown}"), &credential, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{absent}");
    let strip = |body: &str| {
        let mut problem: Value = serde_json::from_str(body).expect("a problem document");
        problem
            .as_object_mut()
            .map(|members| members.remove("instance"));
        problem
    };
    assert_eq!(strip(&other), strip(&absent), "one answer for both");
    let (status, body) = send(
        &app,
        "GET",
        &format!("/ehr/{subjectless}"),
        &credential,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(strip(&body), strip(&absent), "an EHR naming no patient too");

    // A TRC patient no EHR belongs to reaches nothing.
    let stranger = token(Some("SYNTHETIC-9"), PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &stranger, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.contains("trc-patient-mismatch"), "{body}");

    // Each mismatch is a security event, recorded once per request.
    crate::party_binding_http::refusal_rows(&db.pool(), "refused-trc-patient-mismatch", 4).await;
}

#[tokio::test]
async fn a_contact_point_request_without_its_trc_patient_is_refused_before_the_index() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let credential = token(None, PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body.contains("ERROR_SEC_DATA_INTEGRITY_NOT_ENSURED"),
        "{body}"
    );
    crate::party_binding_http::refusal_rows(&db.pool(), "refused-trc-missing", 1).await;
    let resolutions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit.access_trail WHERE domain = 'linkage'")
            .fetch_one(&db.pool())
            .await
            .expect("query");
    assert_eq!(resolutions, 0, "the EHR index was never asked");
}

#[tokio::test]
async fn a_contact_point_discards_a_dispensation_of_its_point_of_care_within_the_window() {
    let (_db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, version) = dispense(&app, &mine, &credential, &point_of_care(PROVIDER)).await;
    assert_eq!(status, StatusCode::CREATED, "the dispensation commits");

    // Another point of care may not discard it.
    let elsewhere = token(Some("SYNTHETIC-1"), "urn:oid:1.2.3.5", &json!({}));
    let path = format!("/ehr/{mine}/composition/{version}");
    let (status, body) = send(&app, "DELETE", &path, &elsewhere, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("another point of care"), "{body}");

    // A token whose permissions lack PPD-046 may not discard it either.
    let unpermitted = token(
        Some("SYNTHETIC-1"),
        PROVIDER,
        &json!({ "permissions": ["PRD-010"] }),
    );
    let (status, body) = send(&app, "DELETE", &path, &unpermitted, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("PPD-046"), "{body}");

    // The dispensing point of care discards it, as a logical delete.
    let permitted = token(
        Some("SYNTHETIC-1"),
        PROVIDER,
        &json!({ "permissions": ["urn:oasis:names:tc:xspa:1.0:subject:hl7:permission:PPD-046"] }),
    );
    let (status, body) = send(&app, "DELETE", &path, &permitted, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

#[tokio::test]
async fn a_dispensation_without_ppd_046_and_a_discard_after_the_window_are_refused() {
    let (db, svc, app) = serve(eprescription(1)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let unpermitted = token(
        Some("SYNTHETIC-1"),
        PROVIDER,
        &json!({ "permissions": ["PRD-010"] }),
    );
    let (status, body) = dispense(&app, &mine, &unpermitted, &point_of_care(PROVIDER)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("PPD-046"), "{body}");

    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, version) = dispense(&app, &mine, &credential, &point_of_care(PROVIDER)).await;
    assert_eq!(status, StatusCode::CREATED, "the dispensation commits");
    // NOTE: the one-hour window is the shortest an agreement holds, so the
    // dispensation is moved two hours back to fall outside it.
    sqlx::query(
        "UPDATE clinical.version SET committed_at = committed_at - interval '2 hours' \
         WHERE vo_id = $1::uuid",
    )
    .bind(version.split("::").next().expect("a container"))
    .execute(&db.pool())
    .await
    .expect("the dispensation moves back");
    let path = format!("/ehr/{mine}/composition/{version}");
    let (status, body) = send(&app, "DELETE", &path, &credential, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("discard window has passed"), "{body}");
}

/// The external committer of a contact point's caller, as the stored
/// `AUDIT_DETAILS` carries it (#5144).
fn relayed_committer() -> Value {
    json!({ "_type": "PARTY_IDENTIFIED", "name": "Synthetic Pharmacist", "identifiers": [
        { "_type": "DV_IDENTIFIER", "issuer": IDA_ISSUER, "id": NAME_ID,
          "type": format!("hp_identifier:{NAME_ID_FORMAT}") },
        { "_type": "DV_IDENTIFIER", "issuer": CONTACT_POINT, "id": "hp-nameid",
          "type": "oauth2" } ] })
}

/// A contact point's dispensation records the HP Identity Assertion's
/// `NameID` under the assertion's issuer, typed by its format, beside the
/// voucher's login, and its discard is a logical delete under the same
/// committer; a dispensation without the `organization-id` is refused with
/// `422` (#5144).
#[tokio::test]
async fn a_contact_points_dispensation_and_discard_record_the_ida_nameid() {
    let (_db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, body) = dispense(&app, &mine, &credential, &[(AUTHORITY, PROVIDER)]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("organization-id"), "{body}");

    let (status, version) = dispense(&app, &mine, &credential, &point_of_care(PROVIDER)).await;
    assert_eq!(status, StatusCode::CREATED, "the dispensation commits");
    let vo = version.split("::").next().expect("the versioned object id");
    let (status, body) = send(
        &app,
        "DELETE",
        &format!("/ehr/{mine}/composition/{version}"),
        &credential,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = send(
        &app,
        "GET",
        &format!("/ehr/{mine}/versioned_composition/{vo}/revision_history"),
        &credential,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let history: Value = serde_json::from_str(&body).expect("a REVISION_HISTORY");
    let audits: Vec<&Value> = history["items"]
        .as_array()
        .expect("the revision history items")
        .iter()
        .flat_map(|item| item["audits"].as_array().into_iter().flatten())
        .collect();
    assert_eq!(audits.len(), 2, "the dispensation and its discard: {body}");
    for audit in audits {
        assert_eq!(audit["committer"], relayed_committer(), "{body}");
    }
    assert_eq!(
        history["items"][1]["audits"][0]["change_type"]["defining_code"]["code_string"],
        json!("523"),
        "the discard is a logical delete: {body}"
    );
}

/// #5011: a token of any of the seven authentication classes is admitted,
/// whatever level country B gave the professional (MyHealth@EU Requirements
/// Catalogue 10.0.0, the authentication classes of `ferrohealth-smart`'s
/// contact-point check).
#[tokio::test]
async fn a_token_of_every_authentication_class_is_admitted() {
    let (_db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    for class in ferrohealth_smart::federation::contact::AUTHENTICATION_CLASSES {
        let credential = token(
            Some("SYNTHETIC-1"),
            PROVIDER,
            &json!({ "authentication_method": class }),
        );
        let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
        assert_eq!(status, StatusCode::OK, "{class}: {body}");
    }
}

/// #5011: the access record of a contact point's read carries the HP
/// Identity Assertion and TRC assertion ids and the authentication class, as
/// asserted fields, and never the token that carried them.
#[tokio::test]
async fn a_contact_points_access_record_carries_its_assertion_ids_and_never_the_token() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let pool = db.pool();
    let mut row = None;
    for _ in 0..50 {
        row = sqlx::query_scalar::<_, String>(
            "SELECT to_jsonb(e)::text FROM audit.access_trail e \
             WHERE binding = 'external' AND operation = 'ehr_get_by_id'",
        )
        .fetch_optional(&pool)
        .await
        .expect("query");
        if row.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let row = row.expect("the external read is recorded");
    for asserted in [
        "urn:uuid:ida-1",
        "urn:uuid:trc-1",
        "urn:uuid:msg-1",
        ferrohealth_smart::federation::contact::AUTHENTICATION_CLASSES[4],
    ] {
        assert!(row.contains(asserted), "{asserted} is recorded: {row}");
    }
    let raw = credential.trim_start_matches("Bearer ");
    let signature = raw.rsplit('.').next().expect("a signed token");
    assert!(!row.contains(signature), "the token is never recorded");
}

/// The shipped patient template, which the default mapping names.
const PATIENT: &str = "openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0";

/// A patient `PERSON` of [`PATIENT`] carrying `id` under [`NAMESPACE`] at
/// the patient identifier path.
fn patient_person(id: &str) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.patient.v3";
    let named = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    json!({
        "_type": "PERSON", "archetype_node_id": archetype, "name": named("Patient"),
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "template_id": { "_type": "TEMPLATE_ID", "value": PATIENT } },
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": named("Details"),
            "items": [{ "_type": "ELEMENT", "archetype_node_id": "id3", "name": named("Identifier"),
                "value": { "_type": "DV_IDENTIFIER", "issuer": NAMESPACE, "id": id, "type": "NI" } }] },
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6", "name": named("Legal name"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "name": named("Name"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "id8", "name": named("Full name"),
                            "value": named("Synthetic Patient") }] } }]
    })
}

/// Under `pixm`, a contact point's request is admitted from the patient
/// `PERSON` that carries its TRC patient, and makes no ITI-83 call (#5648).
#[tokio::test]
async fn under_pixm_a_contact_points_request_makes_no_pix_call() {
    let pix = stub_server::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(503))
        .mount(&pix)
        .await;
    let source = ferroehr::service::ehr_index::ihe::IheIdentitySource::new(
        &ferroehr::service::ehr_index::config::PixmConfig {
            endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
                url: ferrohealth_secret::secret_url::SecretUrl::new(pix.uri()),
                ..ferrohealth_smart::config::endpoint::EndpointSection::default()
            },
            assigning_authority: "urn:oid:2.999.7.1".to_owned(),
            ..ferroehr::service::ehr_index::config::PixmConfig::default()
        },
    )
    .expect("the identity source builds");
    let (_db, pool) = common::migrated_pool().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_ehr_index(EhrIndexProvider::Ihe(Arc::new(source)));
    svc.seed_default_definitions()
        .await
        .expect("the shipped definitions are seeded");
    let mapping = ferroehr::party_binding::BindingMapping::default()
        .with_patient(PATIENT, "/details[id2]/items[id3]")
        .expect("the patient path compiles");
    let (svc, app) = serve_over(eprescription(24), &pool, svc.with_binding_mapping(mapping)).await;
    let created = Box::pin(svc.party_create(
        ferroehr::service::demographic::types::PartyKind::Person,
        crate::party_binding_http::write(&patient_person("SYNTHETIC-1"), "532", None),
    ))
    .await
    .expect("the patient commits");
    let uid = crate::party_binding_http::uid(&created);
    let person = uid.split("::").next().expect("a version uid");
    let mine = ehr_naming(&svc, &svc.grants().namespace(), person).await;
    let theirs = patient_ehr(&svc, "SYNTHETIC-2").await;

    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    for _ in 0..3 {
        let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = send(&app, "GET", &format!("/ehr/{theirs}"), &credential, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.contains("trc-patient-mismatch"), "{body}");
    assert_eq!(
        pix.received_requests().await.expect("recorded").len(),
        0,
        "no request of a contact point waits on the PIX Manager"
    );
}

/// What a caller is told whose number is one of more than one patient.
pub(crate) const SHARED: &str = "states this patient number for more than one patient";

/// The patient index states the number `id` of the domain `issuer` for each of `patients`
/// as well.
pub(crate) async fn stated_for(pool: &sqlx::PgPool, (issuer, id): (&str, &str), patients: &[&str]) {
    for patient in patients {
        sqlx::query(
            "INSERT INTO party.pmir_number_claim (id, issuer, value, identifier_type, pix_id) \
             VALUES ($1, $2, $3, 'NI', $4)",
        )
        .bind(uuid::Uuid::now_v7())
        .bind(issuer)
        .bind(id)
        .bind(patient)
        .execute(pool)
        .await
        .expect("the claim is stored");
    }
}

/// A contact point knows its patient by the number alone, so one the patient index states
/// for two patients opens no record, and the answer says why, the same for every EHR it
/// names. It ends once the index states the number for one (#8857).
#[tokio::test]
async fn a_contact_point_opens_no_record_by_a_number_of_two_patients() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let theirs = patient_ehr(&svc, "SYNTHETIC-2").await;
    let pool = db.pool();
    stated_for(&pool, (NAMESPACE, "SYNTHETIC-1"), &["pix-a", "pix-b"]).await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    for ehr in [&mine, &theirs] {
        let (status, body) = send(&app, "GET", &format!("/ehr/{ehr}"), &credential, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert!(body.contains(SHARED), "{body}");
        assert!(body.contains("ERROR_EP_NOT_FOUND"), "{body}");
        let problem: Value = serde_json::from_str(&body).expect("a problem document");
        let said = problem["detail"].as_str().expect("a detail");
        for hidden in [mine.as_str(), "SYNTHETIC", "pix-", "two"] {
            assert!(!said.contains(hidden), "{hidden} is named: {said}");
        }
    }
    crate::party_binding_http::refusal_rows(&pool, "refused-trc-patient-mismatch", 2).await;
    crate::party_binding_http::shared_number_rows(&pool, 2).await;

    sqlx::query("DELETE FROM party.pmir_number_claim")
        .execute(&pool)
        .await
        .expect("the index states it for one");
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A `PERSON` that carries the number `id` of the domain `issuer` and is closed, as a refill
/// leaves one the store had lost the number of.
pub(crate) async fn close_number(pool: &sqlx::PgPool, (issuer, id): (&str, &str)) {
    sqlx::query(
        "WITH p AS (INSERT INTO party.binding_patient_identifier \
             (holder_id, ordinal, issuer, identifier_type, value, lifecycle_state, sign_in) \
             VALUES ($1, 0, $2, 'NI', $3, '532', false) RETURNING holder_id) \
         INSERT INTO party.pmir_closed_number (person_id) SELECT holder_id FROM p",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(issuer)
    .bind(id)
    .execute(pool)
    .await
    .expect("the number is closed");
}

/// While the store cannot say whose the number is, a contact point is told that it cannot
/// be answered now, and never that there is no such patient (#8881).
#[tokio::test]
async fn a_contact_point_is_not_told_nobody_while_the_number_is_closed() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let pool = db.pool();
    close_number(&pool, (NAMESPACE, "SYNTHETIC-1")).await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    sqlx::query("DELETE FROM party.pmir_closed_number")
        .execute(&pool)
        .await
        .expect("the index says whose it is");
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Whether the number is one of two patients costs a contact point's request one statement.
#[tokio::test]
async fn a_contact_points_request_reads_once_whether_its_number_is_of_two_patients() {
    let (db, svc, app) = serve(eprescription(24)).await;
    let mine = patient_ehr(&svc, "SYNTHETIC-1").await;
    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the testkit server loads it");
    let read = "SELECT EXISTS (SELECT FROM pmir_number_claim c";
    let before = crate::cold_start_burst::calls(&pool, read).await;
    let credential = token(Some("SYNTHETIC-1"), PROVIDER, &json!({}));
    let (status, body) = send(&app, "GET", &format!("/ehr/{mine}"), &credential, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after = crate::cold_start_burst::calls(&pool, read).await;
    assert_eq!(after - before, 1, "one read of the claims");
}
