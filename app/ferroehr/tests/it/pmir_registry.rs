// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Patient Identity Registry the PMIR cases ask (ITI-78, PDQm 3.2.0
//! §2:3.78.4.3): it answers each patient as the messages written so far state them,
//! or as a case says they stand.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use fhir_types::r4::patient::Patient;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use stub_server::MockServer;
use uuid::Uuid;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, Request, ResponseTemplate};

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::subscribe::Subscription;

/// The patients by `Patient.id`; one that is not in use has no answer.
static PATIENTS: Mutex<BTreeMap<String, Patient>> = Mutex::new(BTreeMap::new());

fn patients() -> MutexGuard<'static, BTreeMap<String, Patient>> {
    PATIENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The Registry decides what `notices` state.
pub(crate) fn decided(notices: &[Notice]) {
    let mut patients = patients();
    for notice in notices {
        match notice {
            Notice::Created(patient) | Notice::Updated(patient) | Notice::Merged(patient) => {
                let id = patient.id.clone().expect("a Patient.id");
                patients.insert(id, Patient::clone(patient));
            }
            Notice::Deleted(patient) => {
                patients.remove(patient.id.as_ref().expect("a Patient.id"));
            }
            _ => panic!("a notice the stub Registry does not know"),
        }
    }
}

/// The Registry has no answer for the patient `id` any more.
pub(crate) fn left_out(id: &str) {
    patients().remove(id);
}

/// The Registry, reached for as long as it is held.
pub(crate) struct Registry {
    _server: MockServer,
    pub(crate) subscription: Subscription,
}

/// The Registry with the patients as they stand whenever it is asked.
pub(crate) async fn registry() -> Registry {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex("^/fhir/Patient/[^/]+$"))
        .respond_with(|request: &Request| {
            let id = request.url.path().rsplit('/').next().unwrap_or_default();
            let answer = match patients().get(id) {
                Some(patient) => ResponseTemplate::new(200)
                    .set_body_json(serde_json::to_value(patient).expect("the Patient writes")),
                None => ResponseTemplate::new(404).set_body_json(json!({
                    "resourceType": "OperationOutcome",
                    "issue": [{ "severity": "error", "code": "not-found" }] })),
            };
            answer.insert_header("content-type", "application/fhir+json")
        })
        .mount(&server)
        .await;
    Registry {
        subscription: crate::pmir_subscription::subscription(&server),
        _server: server,
    }
}

/// One turn of the applier of `svc`, which asks the Registry.
pub(crate) async fn apply_next(svc: &FerroEhrService) -> Result<Option<Applied>, ServiceError> {
    let registry = registry().await;
    Box::pin(svc.pmir_apply_next(Uuid::now_v7(), &registry.subscription)).await
}
