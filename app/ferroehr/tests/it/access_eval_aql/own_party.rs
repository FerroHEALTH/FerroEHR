// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A query over parties by a caller confined to one record reads the `PERSON`
//! their login is bound to and no other party, in the statement itself. No
//! openEHR spec governs who reads a party: our own design.

use super::*;
use crate::admin_fixture::{party_relationship, person};
use crate::fixtures::{create_party, create_relationship};

/// Commits a `PERSON` named `name` and an EHR whose subject it is; their ids.
async fn patient(world: &World, name: &str) -> (String, EhrId) {
    let body = person(
        name,
        &json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
            "name": { "_type": "DV_TEXT", "value": "family" },
            "value": { "_type": "DV_TEXT", "value": name } }]),
    );
    let party = create_party(&world.svc, uv(&body, "249", None))
        .await
        .expect("the PERSON is created")
        .0;
    let ehr = create_ehr_for_party(&world.svc, VoId(party)).await;
    (party.to_string(), ehr)
}

/// The first column of `aql` as `ask` reads it, a version by its object.
async fn first(world: &World, ask: &Ask, aql: &str) -> Vec<String> {
    let mut read: Vec<String> = rows(world, ask, aql, None)
        .await
        .iter()
        .map(|row| {
            let cell = row[0]
                .as_str()
                .map_or_else(|| row[0].to_string(), str::to_owned);
            cell.split("::").next().unwrap_or_default().to_owned()
        })
        .collect();
    read.sort();
    read
}

/// The queries that name each party they read.
const PARTIES: [&str; 6] = [
    "SELECT p/uid/value FROM PERSON p",
    "SELECT p/uid/value FROM ACTOR p",
    "SELECT p/uid/value FROM PARTY p",
    "SELECT DISTINCT p/uid/value FROM PERSON p",
    "SELECT p/uid/value, i/name/value FROM PERSON p CONTAINS PARTY_IDENTITY i",
    "SELECT p/uid/value FROM VERSION v[ALL_VERSIONS] CONTAINS PERSON p",
];
const RECORDS: &str = "SELECT e/ehr_id/value FROM PERSON p CONTAINS EHR e";
const PERSONS: &str = "SELECT COUNT(p/uid/value) FROM PERSON p";
const RELATIONSHIPS: &str = "SELECT r/uid/value FROM PARTY_RELATIONSHIP r";

#[tokio::test]
async fn a_confined_caller_queries_their_own_person_alone() {
    let world = Box::pin(World::new()).await;
    let (own, own_ehr) = patient(&world, "Own").await;
    let (other, _) = patient(&world, "Other").await;
    let related = party_relationship("relative", &other, &own);
    create_relationship(&world.svc, uv(&related, "249", None))
        .await
        .expect("the relationship is created");

    let professional = Ask::professional(&world);
    for aql in PARTIES {
        let read = first(&world, &professional, aql).await;
        assert!(
            read.contains(&own) && read.contains(&other),
            "{aql}: {read:?}"
        );
    }
    let read = first(&world, &professional, RELATIONSHIPS).await;
    assert_eq!(read.len(), 1, "a professional reads the relationship");

    for (kind, one_patient_app) in [
        (CallerKind::Subject, false),
        (CallerKind::Representative, false),
        (CallerKind::Professional, true),
    ] {
        let mut ask = Ask::of(&world, kind);
        ask.caller.patient_grants_only = one_patient_app;
        ask.caller.own_ehrs = vec![own_ehr];
        ask.caller.party = Some(own.clone());
        for aql in PARTIES {
            let read = first(&world, &ask, aql).await;
            assert_eq!(read, [own.as_str()], "{kind:?}: {aql}");
        }
        let read = first(&world, &ask, RECORDS).await;
        assert_eq!(read, [own_ehr.to_string()], "{kind:?}: {RECORDS}");
        assert_eq!(first(&world, &ask, PERSONS).await, ["1"], "{kind:?}");
        let read = first(&world, &ask, RELATIONSHIPS).await;
        assert!(read.is_empty(), "{kind:?}: {read:?}");

        ask.caller.party = None;
        for aql in PARTIES.into_iter().chain([RECORDS]) {
            let read = first(&world, &ask, aql).await;
            assert!(
                read.is_empty(),
                "{kind:?} bound to no party: {aql}: {read:?}"
            );
        }
        assert_eq!(first(&world, &ask, PERSONS).await, ["0"], "{kind:?}");
    }
}
