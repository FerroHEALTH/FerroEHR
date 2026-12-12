// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient `PERSON` of the shipped template holds each of its names as a
//! `PARTY_IDENTITY` of its own, named by its usage (#7503). The demographic
//! IM gives a `PARTY` a list of identities, "such as legal name, stage names,
//! aliases, nicknames and so on" (class `PARTY`, `identities`).

use serde_json::{Value, json};

use crate::patient_index::{PATIENT, patient};
use crate::policy_fixtures::{as_admin, create, granting};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A name of the usage `code` (`ac2` of the patient archetype) reading
/// `usage`, with its full, given and family name.
fn name(code: &str, usage: &str, [full, given, family]: [&str; 3]) -> Value {
    let element = |id: &str, label: &str, value: &str| json!({ "_type": "ELEMENT", "archetype_node_id": id, "name": text(label), "value": text(value) });
    json!({ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6",
        "name": { "_type": "DV_CODED_TEXT", "value": usage,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": code } },
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "name": text("Name structure"),
            "items": [
                element("id8", "Full name", full),
                element("id9", "Given name", given),
                element("id10", "Family name", family)
            ] } })
}

#[tokio::test]
async fn a_patient_with_a_legal_name_and_a_maiden_name_commits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
            .with_ehr_index(EhrIndexProvider::Local),
    )
    .await;
    assert_eq!(PATIENT, ferroehr::party_binding::shipped::PATIENT);
    let names = [
        name(
            "at24",
            "Legal name",
            ["Ingrid Vermeulen-Bos", "Ingrid", "Vermeulen-Bos"],
        ),
        name("at23", "Maiden name", ["Ingrid Bos", "Ingrid", "Bos"]),
    ];
    let mut body = patient("Ingrid Vermeulen-Bos", &[], &[]);
    body["identities"] = json!(names);

    let (_, uid) = create(&svc, PartyKind::Person, &body)
        .await
        .expect("a patient with two names commits");
    let read = as_admin(svc.party_get(PartyKind::Person, crate::fixtures::at(&uid), None))
        .await
        .map(|(read, _)| read)
        .expect("read the patient")
        .into_value_response()
        .expect("the stored body parses")
        .body;
    let usages: Vec<&str> = read["identities"]
        .as_array()
        .expect("the patient's identities")
        .iter()
        .filter_map(|identity| identity["name"]["defining_code"]["code_string"].as_str())
        .collect();
    assert_eq!(usages, ["at24", "at23"], "both names are kept: {read}");
}
