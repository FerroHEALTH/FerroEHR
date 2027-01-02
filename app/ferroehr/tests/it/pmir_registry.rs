// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Patient Identity Registry the PMIR cases ask (ITI-78, PDQm 3.2.0): it answers
//! each patient (§2:3.78.4.3) and who has an identifier (§2:3.78.4.1) as the messages
//! written so far state them, or as a case says they stand.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fhir_types::r4::patient::Patient;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::{Value, json};
use stub_server::MockServer;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use url::form_urlencoded;
use uuid::Uuid;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, Request, ResponseTemplate};

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::subscribe::Subscription;

/// The patients by `Patient.id`; one that is not in use has no answer.
static PATIENTS: Mutex<BTreeMap<String, Patient>> = Mutex::new(BTreeMap::new());

/// The patients the Registry fails to answer for.
static SILENT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// What the Registry answers a search with instead, when a case says so.
static INSTEAD: Mutex<Option<ResponseTemplate>> = Mutex::new(None);

/// How many searches it was asked.
static SEARCHES: AtomicUsize = AtomicUsize::new(0);

/// How many times each patient was read, by the `Patient.id`.
static READS: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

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

/// The Registry fails when it is asked about the patient `id`.
pub(crate) fn silent_about(id: &str) {
    SILENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.to_owned());
}

/// The Registry answers about the patient `id` again.
pub(crate) fn answers_for(id: &str) {
    SILENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(id);
}

/// The Registry answers each search with `answer`, or as it holds the patients again.
pub(crate) fn searched(answer: Option<ResponseTemplate>) {
    *INSTEAD.lock().unwrap_or_else(PoisonError::into_inner) = answer;
}

/// The answer of a Registry that does not know the domain of the identifier searched by (PDQm
/// 3.2.0 §2:3.78.4.1.3, Case 4).
pub(crate) fn domain_unknown() -> ResponseTemplate {
    ResponseTemplate::new(404)
        .insert_header("content-type", "application/fhir+json")
        .set_body_json(json!({ "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found" }] }))
}

/// How many searches the Registry was asked since the last call.
pub(crate) fn searches() -> usize {
    SEARCHES.swap(0, Ordering::SeqCst)
}

/// How many times the Registry was asked for the patient `id` since the last call.
pub(crate) fn reads_of(id: &str) -> usize {
    let mut reads = READS.lock().unwrap_or_else(PoisonError::into_inner);
    reads.remove(id).unwrap_or_default()
}

/// The answer to a search by the `identifier` the form `body` names.
pub(crate) fn found(body: &[u8]) -> ResponseTemplate {
    let token = form_urlencoded::parse(body)
        .find(|(name, _)| name == "identifier")
        .map(|(_, token)| token.into_owned())
        .expect("a search by identifier");
    let (system, value) = token.split_once('|').expect("a system and a value");
    let entries: Vec<Value> = patients()
        .iter()
        .filter(|(_, patient)| {
            patient.identifier.iter().any(|identifier| {
                let of = identifier
                    .system
                    .as_ref()
                    .and_then(|uri| uri.value.as_deref());
                let text = identifier
                    .value
                    .as_ref()
                    .and_then(|text| text.value.as_deref());
                (of, text) == (Some(system), Some(value))
            })
        })
        .map(|(id, patient)| {
            json!({ "fullUrl": format!("https://pix.example/fhir/Patient/{id}"),
                "resource": serde_json::to_value(patient).expect("the Patient writes") })
        })
        .collect();
    let mut bundle = json!({ "resourceType": "Bundle", "type": "searchset",
        "total": entries.len() });
    // FHIR R4 json.html, "an array can never be empty": one without a value is left out.
    if !entries.is_empty() {
        bundle["entry"] = Value::Array(entries);
    }
    ResponseTemplate::new(200)
        .set_body_json(bundle)
        .insert_header("content-type", "application/fhir+json")
}

/// The answer to the read of the patient the path of `request` names.
pub(crate) fn read(request: &Request) -> ResponseTemplate {
    let id = request.url.path().rsplit('/').next().unwrap_or_default();
    *READS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(id.to_owned())
        .or_default() += 1;
    let silent = SILENT.lock().unwrap_or_else(PoisonError::into_inner);
    if silent.contains(id) {
        return ResponseTemplate::new(503);
    }
    let answer = match patients().get(id) {
        Some(patient) => ResponseTemplate::new(200)
            .set_body_json(serde_json::to_value(patient).expect("the Patient writes")),
        None => ResponseTemplate::new(404).set_body_json(json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found" }] })),
    };
    answer.insert_header("content-type", "application/fhir+json")
}

/// The Registry, reached for as long as it is held.
pub(crate) struct Registry {
    pub(crate) server: MockServer,
    pub(crate) subscription: Subscription,
}

/// The Registry with the patients as they stand whenever it is asked.
pub(crate) async fn registry() -> Registry {
    on(MockServer::start().await).await
}

async fn on(server: MockServer) -> Registry {
    Mock::given(method("GET"))
        .and(path_regex("^/fhir/Patient/[^/]+$"))
        .respond_with(read)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/fhir/Patient/_search"))
        .respond_with(|request: &Request| {
            SEARCHES.fetch_add(1, Ordering::SeqCst);
            let instead = INSTEAD.lock().unwrap_or_else(PoisonError::into_inner);
            instead.clone().unwrap_or_else(|| found(&request.body))
        })
        .mount(&server)
        .await;
    Registry {
        subscription: crate::pmir_subscription::subscription(&server),
        server,
    }
}

/// A Registry that answers about one patient only when it is told to.
pub(crate) struct Holding {
    pub(crate) registry: Registry,
    /// That the patient was asked about, once each time.
    pub(crate) asked: UnboundedReceiver<()>,
    /// Lets one answer go.
    pub(crate) answer: Sender<()>,
}

/// The Registry, which holds each answer about the patient `pix` until `answer` lets it go.
pub(crate) async fn held_at(pix: &str) -> Holding {
    let server = MockServer::start().await;
    let (tell, asked) = unbounded_channel();
    let (answer, go) = channel();
    let go = Mutex::new(go);
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{pix}")))
        .respond_with(move |request: &Request| {
            tell.send(()).expect("the case listens");
            let go = go.lock().unwrap_or_else(PoisonError::into_inner);
            go.recv().expect("the case lets it go");
            read(request)
        })
        .with_priority(1)
        .mount(&server)
        .await;
    Holding {
        registry: on(server).await,
        asked,
        answer,
    }
}

/// One turn of the applier of `svc`, which asks the Registry.
pub(crate) async fn apply_next(svc: &FerroEhrService) -> Result<Option<Applied>, ServiceError> {
    let registry = registry().await;
    Box::pin(svc.pmir_apply_next(Uuid::now_v7(), &registry.subscription)).await
}
