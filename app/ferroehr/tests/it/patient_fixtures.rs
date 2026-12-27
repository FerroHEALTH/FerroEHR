// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Invented patients for the cases that read whom a record is about: a
//! `PERSON` of the shipped template or of another, and its EHR.

use serde_json::{Value, json};

use crate::fixtures::create_ehr_for_party;
use crate::patient_index::PATIENT;
use crate::policy_fixtures::{create, granting};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A patient `PERSON` of the shipped template with its full name, date of
/// birth and sex (`at10` male, `at11` female).
pub(crate) fn patient(name: &str, birth_date: &str, sex: (&str, &str)) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.patient.v3";
    json!({
        "_type": "PERSON", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "template_id": { "_type": "TEMPLATE_ID", "value": PATIENT } },
        "name": text(name),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": text("Details"),
            "items": [
                { "_type": "ELEMENT", "archetype_node_id": "id4", "name": text("Date of birth"),
                  "value": { "_type": "DV_DATE", "value": birth_date } },
                { "_type": "ELEMENT", "archetype_node_id": "id5", "name": text("Sex"),
                  "value": { "_type": "DV_CODED_TEXT", "value": sex.1,
                      "defining_code": { "_type": "CODE_PHRASE",
                          "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                          "code_string": sex.0 } } }
            ] },
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6", "name": text("Legal name"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "name": text("Name structure"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "id8", "name": text("Full name"),
                            "value": text(name) }] } }]
    })
}

pub(crate) const FEMALE: (&str, &str) = ("at11", "Female");

/// A service with the default mapping over a fresh database.
pub(crate) async fn service() -> (testkit::TestDb, FerroEhrService) {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&db.pool()),
    ))
    .await;
    (db, svc)
}

/// An EHR whose subject is a new patient `PERSON` `body`.
pub(crate) async fn ehr_of(svc: &FerroEhrService, body: &Value) -> ferroehr::ids::EhrId {
    let (person, _) = create(svc, PartyKind::Person, body)
        .await
        .expect("the patient is created");
    create_ehr_for_party(svc, person).await
}

/// `body` as a `PERSON` of another archetype and of no template, with each
/// identity of `identities` a purpose and the texts of its structure.
pub(crate) fn elsewhere(identities: &[(&str, &[&str])]) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.example_person.v1";
    let identities: Vec<Value> = identities
        .iter()
        .map(|(purpose, texts)| {
            let items: Vec<Value> = texts
                .iter()
                .map(|value| {
                    json!({ "_type": "ELEMENT", "archetype_node_id": "at0003",
                        "name": text("Part"), "value": text(value) })
                })
                .collect();
            json!({ "_type": "PARTY_IDENTITY", "archetype_node_id": "at0001",
                "name": text(purpose),
                "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0002",
                    "name": text("Name structure"), "items": items } })
        })
        .collect();
    json!({
        "_type": "PERSON", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "name": text("Person"),
        "identities": identities
    })
}
