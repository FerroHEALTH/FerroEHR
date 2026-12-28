// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person with two EHRs, as after a merge at the patient index, at the wire
//! (#8330): a lookup by subject and the subject of either record name the other
//! to who may read it, and answer anyone else as when there is no other. RM EHR
//! IM leaves two EHRs of one person to the system: our own design.

use axum::Router;
use axum::body::Body;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::access_confidentiality_http::marked;
use crate::access_evaluator_http::{app, credential, directive, send};
use crate::common;
use crate::common::{BASE, EXT, TEST_SUBJECTS};
use crate::hospital::world::{coded_in, identities, text};
use crate::party_binding_http::write;

/// The id every request here carries, so two answers differ in nothing else.
const REQUEST: &str = "0190a0f0-0000-7000-8000-000000008330";

/// What a `GET` of `uri` answers `user`: the status, the headers but the date,
/// and the body, a problem without the `instance` that names the request by the
/// server's own id.
async fn get(app: &Router, user: &str, uri: &str) -> (StatusCode, HeaderMap, String) {
    let request = Request::get(uri)
        .header(header::AUTHORIZATION, credential(user))
        .header(header::ACCEPT, "application/json")
        .header("x-request-id", REQUEST)
        .body(Body::empty())
        .expect("a request");
    let (status, mut headers, body) = common::send(app, request).await;
    headers.remove(header::DATE);
    if status.is_success() {
        return (status, headers, body);
    }
    let mut problem: Value = serde_json::from_str(&body).expect("a problem");
    let named = problem
        .as_object_mut()
        .and_then(|problem| problem.remove("instance"));
    assert!(named.is_some(), "a problem names its request: {body}");
    headers.remove(header::CONTENT_LENGTH);
    (status, headers, problem.to_string())
}

/// The `Link`s of `headers`.
fn links(headers: &HeaderMap) -> Vec<&str> {
    headers
        .get_all(header::LINK)
        .iter()
        .map(|link| link.to_str().expect("a Link of ASCII"))
        .collect()
}

/// Commits a `PERSON` that declares each of `pseudonyms`, as the server itself: a
/// caller needs the `write_care_relationship` grant for a record subject.
async fn person(svc: &FerroEhrService, pseudonyms: &[&str]) {
    let subjects: Vec<Value> = pseudonyms
        .iter()
        .map(|pseudonym| {
            json!({ "_type": "ELEMENT", "archetype_node_id": "at0036",
                "name": coded_in("openehr_access", "record_subject"),
                "value": { "_type": "DV_IDENTIFIER", "issuer": TEST_SUBJECTS,
                           "id": pseudonym, "type": "PI" } })
        })
        .collect();
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.person.v1";
    let body = json!({ "_type": "PERSON", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "name": text("Ada Voorbeeld"), "identities": identities("Ada Voorbeeld"),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0009",
                     "name": text("details"), "items": subjects } });
    Box::pin(svc.party_create(PartyKind::Person, write(&body, "532", None)))
        .await
        .expect("the PERSON commits");
}

/// An EHR whose subject is `pseudonym`; its id.
async fn ehr(app: &Router, pseudonym: &str) -> String {
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/ehr"),
        "root",
        None,
        Some(("application/json", common::subject_status(pseudonym))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    serde_json::from_str::<Value>(&body).expect("EHR json")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned()
}

/// The `EHR_STATUS` object of `ehr`.
async fn status_of(svc: &FerroEhrService, ehr: EhrId) -> VoId {
    let read = svc.ehr_read(ehr).await.expect("the EHR reads").body;
    let read = openehr_its::json::to_canonical_value(&read);
    let id = read["ehr_status"]["id"]["value"].as_str();
    VoId(id.expect("EHR.ehr_status").parse().expect("a uuid"))
}

#[tokio::test]
async fn a_person_with_two_records_is_told_of_the_other_only_to_who_may_read_it() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let (a, b) = (Uuid::now_v7().to_string(), Uuid::now_v7().to_string());
    person(&svc, &[&a, &b]).await;
    let lookup = |subject: &str| {
        format!("{BASE}/ehr?subject_id={subject}&subject_namespace={TEST_SUBJECTS}")
    };
    let first = ehr(&app, &a).await;
    let about = |ehr: &str| format!("{EXT}/ehr/{ehr}/subject");

    let alone = get(&app, "nurse", &lookup(&a)).await;
    assert_eq!(alone.0, StatusCode::OK, "{}", alone.2);
    assert_eq!(links(&alone.1), Vec::<&str>::new(), "one record");
    let subject_alone = get(&app, "nurse", &about(&first)).await;
    assert_eq!(subject_alone.0, StatusCode::OK, "{}", subject_alone.2);
    assert!(!subject_alone.2.contains("other_ehrs"), "one record");
    let unfiled = get(&app, "nurse", &lookup(&b)).await;
    assert_eq!(unfiled.0, StatusCode::NOT_FOUND, "{}", unfiled.2);
    let related = |ehr: &str| format!("<{BASE}/ehr/{ehr}>; rel=\"related\"");
    assert_eq!(
        links(&unfiled.1),
        [related(&first)],
        "the person has a record under the other reference"
    );

    let second = ehr(&app, &b).await;
    for (subject, own, other) in [(&a, &first, &second), (&b, &second, &first)] {
        let found = get(&app, "nurse", &lookup(subject)).await;
        assert_eq!(found.0, StatusCode::OK, "{}", found.2);
        assert!(found.2.contains(own.as_str()), "{}", found.2);
        assert_eq!(links(&found.1), [related(other)]);
        let shown = get(&app, "nurse", &about(own)).await;
        let shown: Value = serde_json::from_str(&shown.2).expect("the subject");
        assert_eq!(shown["other_ehrs"], json!([other]));
    }

    let second_id = second.parse().expect("an EHR id");
    let status = status_of(&svc, second_id).await;
    let mut hidden = common::access_settings("open", &[]);
    hidden["directives"] = json!([directive(
        "restriction",
        "deny",
        &json!({ "data": [{ "objects": [{ "_type": "OBJECT_REF", "namespace": "local",
            "type": "VERSIONED_EHR_STATUS",
            "id": { "_type": "HIER_OBJECT_ID", "value": status.0.to_string() } }] }] }),
    )]);
    let gone = async |case: &str| {
        assert_eq!(
            get(&app, "nurse", &lookup(&a)).await,
            alone,
            "{case}: a record the caller may not read leaves nothing in the answer"
        );
        assert_eq!(get(&app, "nurse", &about(&first)).await, subject_alone);
        assert_eq!(
            get(&app, "nurse", &lookup(&b)).await,
            unfiled,
            "{case}: and reads as a reference that names no record"
        );
    };
    for (case, settings) in [
        ("the record is marked", marked("V")),
        ("its EHR_STATUS alone is hidden", hidden),
    ] {
        common::commit_access_settings(&svc, second_id, settings).await;
        gone(case).await;
    }
    let open = common::access_settings("open", &[]);
    common::commit_access_settings(&svc, second_id, open).await;
    let found = get(&app, "nurse", &lookup(&b)).await;
    assert_eq!(found.0, StatusCode::OK, "read again: {}", found.2);
    svc.restrict_processing(second_id, Some(status), "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR_STATUS");
    gone("its EHR_STATUS alone is under a restriction of processing").await;
}
