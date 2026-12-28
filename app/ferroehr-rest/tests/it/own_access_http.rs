// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Own access has one source, the party binding (#6080). `ferrohealth-smart`
//! reads a token as the patient's own (`Caller::is_the_person`) when its
//! `fhirUser` is `Patient/<x>`, its `patient` claim is `x` and it names no
//! actor (SMART App Launch 2.2.0, Scopes and Launch Context). FerroEHR checks that reading against
//! the binding and never grants on it: the login has to bind the `PERSON`
//! the EHR's subject names. Each refusal reuses a binding code the access
//! record already carries:
//!
//! - a login that binds no `PERSON`: `refused-unbound`;
//! - a login bound to a professional's `PERSON`: `refused-wrong-marker`;
//! - a launch EHR whose subject is another `PERSON`: `refused-representation-unrecorded`.
//!
//! No openEHR spec governs resolving a login to a party: our own design.

use std::sync::Arc;

use axum::Router;
use ferroehr::party_binding::source::BindingSource;
use ferroehr_rest::extensions::access::authn::Authenticator;
use ferroehr_rest::extensions::management::Observability;
use ferroehr_rest::state::AppState;
use ferrohealth_smart::party::source::{Lookup, PartyRecord, PartySource, Query, SourceError};
use ferrohealth_smart::party::{Markers, PartyRef, PartyState};
use http::StatusCode;
use serde_json::json;

use crate::common::{self, BASE};
use crate::party_binding_http::{service, token};
use crate::representation_http::{STRANGER, config, ehr};

/// The `PERSON` every login of [`Source`] binds.
const PERSON: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";

/// The scopes of a patient's own launch: `patient/` alone.
const PATIENT_SCOPES: &str = "patient/composition-*.rs";

/// A party source answering every login with the `PERSON` it names, of its
/// markers, or with no party at all.
struct Source(Option<Markers>, String);

impl BindingSource for Source {}

impl PartySource for Source {
    fn lookup<'a>(
        &'a self,
        _query: &'a Query<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Lookup, SourceError>> + Send + 'a>> {
        let parties = self
            .0
            .map(|markers| {
                PartyRecord::new(
                    PartyRef::new("demographic", "PERSON", &*self.1),
                    PartyState::Active,
                    markers,
                )
            })
            .into_iter()
            .collect();
        Box::pin(async move { Ok(Lookup::Parties(parties)) })
    }
}

/// The router over `svc`, looking every login up in `source`.
async fn router(svc: Arc<ferroehr::service::FerroEhrService>, source: Source) -> Router {
    let config = config();
    common::open_configured_key_spaces(&config).await;
    let authenticator = Authenticator::new(
        &config,
        Some(Arc::new(source)),
        Arc::new(ferrohealth_smart::sender::replay::MemoryReplayStore::new()),
    )
    .await
    .expect("the binding builds");
    let observability = Observability::default();
    observability.lifecycle.booted();
    let state = AppState::with_parts(config, svc, None, observability);
    ferroehr_rest::router::router(state, authenticator)
}

/// A token of the login `eva-login` whose `fhirUser` is `Patient/<fhir_user>`,
/// whose `patient` claim is `patient`, granting `scope`, launched for `ehr`
/// when given.
fn patient_token(fhir_user: &str, patient: &str, scope: &str, ehr: Option<&str>) -> String {
    let mut claims = json!({
        "fhirUser": format!("Patient/{fhir_user}"),
        "patient": patient,
        "scope": scope,
    });
    if let Some(ehr) = ehr {
        claims["ehrId"] = json!(ehr);
    }
    token("eva-login", &claims)
}

/// The status and body of `GET` on `path` under the API base as `credential`.
async fn get(app: &Router, path: &str, credential: &str) -> (StatusCode, String) {
    common::send_body(
        app,
        common::req("GET", format!("{BASE}{path}"))
            .auth(credential)
            .accept("application/json")
            .build(),
    )
    .await
}

/// The body of a refusal names the binding code it was refused with.
fn refused_with(body: &str, code: &str) -> bool {
    body.contains(code)
}

#[tokio::test]
async fn a_patients_own_token_bound_to_their_person_reads_their_own_ehr() {
    let (_db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    let stranger = ehr(&svc, Some(STRANGER)).await;
    let app = router(
        Arc::clone(&svc),
        Source(Some(Markers::default()), PERSON.to_owned()),
    )
    .await;
    let credential = patient_token("p-1", "p-1", PATIENT_SCOPES, Some(&own));

    let (code, body) = get(&app, &format!("/ehr/{own}"), &credential).await;
    assert_eq!(code, StatusCode::OK, "her own EHR: {body}");
    let (code, body) = get(&app, &format!("/ehr/{stranger}"), &credential).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "another EHR: {body}");
}

#[tokio::test]
async fn a_patients_own_token_whose_login_binds_no_person_is_refused_unbound() {
    let (_db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    let app = router(Arc::clone(&svc), Source(None, PERSON.to_owned())).await;
    let credential = patient_token("p-1", "p-1", PATIENT_SCOPES, Some(&own));

    let (code, body) = get(&app, &format!("/ehr/{own}"), &credential).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    assert!(refused_with(&body, "refused-unbound"), "{body}");
}

#[tokio::test]
async fn a_patients_own_token_bound_to_a_professional_is_refused_wrong_marker() {
    let (_db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    let professional = Markers {
        professional: true,
        representative: false,
    };
    let app = router(
        Arc::clone(&svc),
        Source(Some(professional), PERSON.to_owned()),
    )
    .await;
    let credential = patient_token("p-1", "p-1", PATIENT_SCOPES, Some(&own));

    let (code, body) = get(&app, &format!("/ehr/{own}"), &credential).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    assert!(refused_with(&body, "refused-wrong-marker"), "{body}");
}

#[tokio::test]
async fn a_patients_own_token_launched_for_another_persons_ehr_is_refused() {
    let (_db, svc) = service().await;
    ehr(&svc, Some(PERSON)).await;
    let stranger = ehr(&svc, Some(STRANGER)).await;
    let app = router(
        Arc::clone(&svc),
        Source(Some(Markers::default()), PERSON.to_owned()),
    )
    .await;
    let credential = patient_token("p-1", "p-1", PATIENT_SCOPES, Some(&stranger));

    let (code, body) = get(&app, &format!("/ehr/{stranger}"), &credential).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    assert!(
        refused_with(&body, "refused-representation-unrecorded"),
        "{body}"
    );
}

/// A professional's token with `patient/` scopes alone, bound to the
/// professional's `PERSON`, is no patient's own: it is a professional
/// confined to its launch context, and its own EHR reading never applies.
#[tokio::test]
async fn a_professional_token_with_patient_scopes_is_not_the_persons_own() {
    let (_db, svc) = service().await;
    let launch = ehr(&svc, Some(STRANGER)).await;
    let professional = Markers {
        professional: true,
        representative: false,
    };
    let app = router(
        Arc::clone(&svc),
        Source(Some(professional), PERSON.to_owned()),
    )
    .await;
    let credential = token(
        "eva-login",
        &json!({ "scope": PATIENT_SCOPES, "ehrId": launch }),
    );

    let (code, body) = get(&app, &format!("/ehr/{launch}"), &credential).await;
    assert_ne!(code, StatusCode::UNAUTHORIZED, "{body}");
    assert!(!refused_with(&body, "refused-wrong-marker"), "{body}");
    assert!(
        !refused_with(&body, "refused-representation-unrecorded"),
        "{body}"
    );
}

/// A token whose `patient` claim is not the `Patient` its `fhirUser` names
/// is no patient's own token, and its `fhirUser` names a patient, never a
/// professional: a login bound to a professional's `PERSON` is refused
/// `refused-wrong-marker`.
#[tokio::test]
async fn a_token_whose_patient_claim_differs_from_its_fhir_user_is_not_the_persons_own() {
    let (_db, svc) = service().await;
    let launch = ehr(&svc, Some(STRANGER)).await;
    let professional = Markers {
        professional: true,
        representative: false,
    };
    let app = router(
        Arc::clone(&svc),
        Source(Some(professional), PERSON.to_owned()),
    )
    .await;
    let credential = patient_token("p-1", "p-2", PATIENT_SCOPES, Some(&launch));

    let (code, body) = get(&app, &format!("/ehr/{launch}"), &credential).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    assert!(refused_with(&body, "refused-wrong-marker"), "{body}");
}

/// The extract of a person's own record holds their own `PERSON` (EHDS Art. 3,
/// Annex I: personal details, contact information; GDPR Art. 15(3)) and masks
/// every other party it refers to (GDPR Art. 15(4)); a representative's extract
/// of the same record masks them all.
#[tokio::test]
async fn a_persons_extract_of_their_own_record_holds_their_own_person_alone() {
    let (_db, svc) = service().await;
    let (person, ehr) = crate::portal_representatives_http::child(&svc).await;
    let (other, _) = crate::portal_representatives_http::child(&svc).await;
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("the template uploads");
    let mut summary = common::ips_canonical_composition();
    summary["composer"] = json!({ "_type": "PARTY_IDENTIFIED", "name": "A composer",
        "external_ref": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": other.to_string() } } });
    let summary: openehr_rm::prelude::Composition =
        openehr_its::json::from_canonical_value(&summary).expect("a COMPOSITION");
    svc.create_composition(
        ferroehr::ids::EhrId(ehr.parse().expect("an EHR id")),
        ferroehr::service::version_update::WriteRequest::new(summary),
    )
    .await
    .expect("the summary commits");

    let export = async |app: &Router, credential: &str| {
        let path = format!("{}/message/export/{ehr}", common::EXT);
        let request = common::req("GET", path).auth(credential).build();
        let (status, body) = common::send_json(app, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["chapters"][1]["items"].as_array().cloned();
        let items = items.expect("a demographics chapter");
        assert_eq!(items.len(), 2, "one item for each reference: {items:?}");
        items
    };
    let masked = |items: &[serde_json::Value], party: &str| {
        items
            .iter()
            .any(|item| item["is_masked"] == json!(true) && item["uid"]["value"] == json!(party))
    };
    let (person, other) = (person.to_string(), other.to_string());

    let source = Source(Some(Markers::default()), person.clone());
    let app = router(Arc::clone(&svc), source).await;
    let credential = patient_token("p-1", "p-1", "patient/composition-*.r", Some(&ehr));
    let items = export(&app, &credential).await;
    let whole: Vec<_> = items
        .iter()
        .filter_map(|item| item.pointer("/item/uid/value"))
        .collect();
    assert_eq!(whole, [&json!(person)], "their own PERSON: {items:?}");
    assert!(masked(&items, &other), "the other one: {items:?}");

    let family = crate::representation_http::Family {
        representative: other.clone(),
        child: person.clone(),
        ehr: ehr.clone(),
    };
    crate::representation_http::stored(&svc, &family).await;
    let source = Arc::new(crate::representation_http::Recorded::of(&family));
    let app = crate::representation_http::router(Arc::clone(&svc), source).await;
    // The product scope would open the DEMOGRAPHIC API, and with it the parties.
    let credential = token(
        "rep-login",
        &json!({ "fhirUser": "RelatedPerson/rep-login", "patient": family.ehr,
            "ehrId": family.ehr, "scope": "user/composition-*.r" }),
    );
    let items = export(&app, &credential).await;
    assert!(
        masked(&items, &person) && masked(&items, &other),
        "a representative: {items:?}"
    );
}
