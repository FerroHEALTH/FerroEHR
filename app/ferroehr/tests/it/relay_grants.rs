// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a relay grant may name as the professional who acted (#8589), over a
//! real PostgreSQL.
//!
//! EHDS Art. 13(4) asks the record to identify the health professional who
//! carried out a registration, so a relayed act names one of an issuer the grant
//! lists. No openEHR spec governs the grants: our own design. Every name and
//! number is invented.

use ferroehr::party_binding::grants::live::relays::{RelayGrantsHealth, UnlistedRelay};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::notice::Notice;
use ferrohealth_health::registry::HealthIndicator as _;
use serde_json::{Value, json};

use crate::committer_binding::service;
use crate::fixtures::{if_match, object};
use crate::system_callers::{commit, example, granted, party, unprocessable, vital_signs};
use crate::system_grants::{
    DEVICES, PROFESSIONALS, create, role_of, system, system_client, writes,
};

/// The issuer under which a sender names itself.
const SENDERS: &str = "urn:example:devices";

/// The page that gives an operator the query for the issuers.
const UPGRADES: &str = include_str!("../../../../website/book/src/upgrades.md");

/// The queries the page marks as `marker`.
fn queries(marker: &str) -> Vec<&'static str> {
    UPGRADES
        .split(&format!("<!-- {marker} -->"))
        .skip(1)
        .filter_map(|rest| rest.split("```").nth(1)?.trim().strip_prefix("text"))
        .collect()
}

/// The rows `svc` answers `aql` with.
async fn rows(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
    assert!(aql.contains("'lab-relay'"), "{aql}");
    let answer = svc
        .execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("a result set");
    answer["rows"].as_array().expect("the rows").clone()
}

/// Takes the list out of the stored relay grant, as a release before it stored
/// one; the `ROLE` that holds the grant.
async fn without_list(db: &testkit::TestDb) -> uuid::Uuid {
    sqlx::query_scalar(
        "UPDATE party.binding_capability SET credentials = jsonb_set(credentials, '{items}', \
             (SELECT jsonb_agg(i) FROM jsonb_array_elements(credentials->'items') AS i \
              WHERE i->'name'->'defining_code'->>'code_string' \
                    IS DISTINCT FROM 'professional_identifier_issuer')) \
         WHERE operation = 'commit_composition' \
             AND credentials::text LIKE '%professional_identifier_issuer%' RETURNING role_id",
    )
    .fetch_one(&db.pool())
    .await
    .expect("one grant")
}

/// `act` with the type `kind` on the identifier of its composer.
fn typed(mut act: Value, kind: &str) -> Value {
    act["composer"]["identifiers"][0]["type"] = json!(kind);
    act
}

/// The act of the system `LAB` that names no clinician, as FerroBRIDGE writes one.
fn of_the_system(example: &Value) -> Value {
    let mut act = typed(
        vital_signs(example, party("LAB", DEVICES, "LAB"), "ward-7"),
        "device",
    );
    act["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "LAB" } });
    act
}

#[tokio::test]
async fn a_sender_is_no_professional_under_a_relay_grant_alone() {
    let (db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab", &template, &["relay"]).await;
    let mut act = vital_signs(&example, party("LAB", SENDERS, "LAB"), "ward-7");
    act["composer"]["identifiers"][0]["type"] = json!("device");
    let stored = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM clinical.version WHERE ehr_id = $1")
            .bind(ehr.0)
            .fetch_one(&db.pool())
            .await
            .expect("the versions")
    };
    let before = stored().await;
    unprocessable(
        commit(&svc, ehr, Some(&lab), &act).await,
        "COMPOSITION.composer",
    );
    assert_eq!(stored().await, before, "nothing is stored");
    // The type tells, also where the grant lists the issuer.
    act["composer"] = party("LAB", PROFESSIONALS, "LAB");
    act["composer"]["identifiers"][0]["type"] = json!("device");
    unprocessable(
        commit(&svc, ehr, Some(&lab), &act).await,
        "COMPOSITION.composer",
    );
    assert_eq!(stored().await, before, "nothing is stored");
    // The professional who performed the act makes the same document one.
    act["context"]["participations"] = json!([{ "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "performer" },
        "performer": party("Dr B", PROFESSIONALS, "hp-2") }]);
    let committed = commit(&svc, ehr, Some(&lab), &act)
        .await
        .expect("a performer of a listed issuer");
    assert_eq!(committed.notices.professional_not_judged, 0);
}

#[tokio::test]
async fn a_grant_from_before_the_list_goes_on_and_says_so() {
    let (db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    granted(&svc, "lab", &template, &["relay"]).await;
    let health = RelayGrantsHealth::new(std::sync::Arc::clone(svc.grants()));
    assert_eq!(svc.grants().unlisted_relays(jiff::Timestamp::now()), []);
    assert!(!format!("{:?}", health.check().await).contains("relay grants that list"));

    let role = without_list(&db).await;
    // A server that starts on that store.
    let svc = crate::fixtures::service_on(&db);
    let lab = system(&svc, "lab").await;
    let act = typed(
        vital_signs(&example, party("LAB", SENDERS, "LAB"), "ward-7"),
        "device",
    );
    let committed = commit(&svc, ehr, Some(&lab), &act)
        .await
        .expect("the relay goes on, also for what names no clinician");
    assert_eq!(committed.notices.professional_not_judged, 1);
    let uid = committed.version_uid().parse().expect("a version uid");
    let (notices, _) = svc
        .composition_notices(ehr, uid)
        .await
        .expect("the notices of the version");
    assert_eq!(notices, [Notice::ProfessionalNotJudged { counted: true }]);

    assert_eq!(
        svc.grants().unlisted_relays(jiff::Timestamp::now()),
        [UnlistedRelay {
            role,
            client_id: "lab".to_owned()
        }]
    );
    let health = RelayGrantsHealth::new(std::sync::Arc::clone(svc.grants()));
    let told = format!("{:?}", health.check().await);
    assert!(
        told.contains("no professional_identifier_issuer: 1;"),
        "{told}"
    );
    // Anyone may read the health document.
    assert!(!told.contains(&role.to_string()), "{told}");
}

#[tokio::test]
async fn the_page_finds_the_issuers_a_relay_stored() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab-relay", &template, &["relay"]).await;
    let other = granted(&svc, "other", &template, &["device", "relay"]).await;
    let composed = vital_signs(&example, party("Dr A", PROFESSIONALS, "hp-1"), "ward-7");
    let mut performed = composed.clone();
    performed["composer"] = party("LAB", SENDERS, "LAB");
    let mut performed = typed(performed, "device");
    performed["context"]["participations"] = json!([{ "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "performer" },
        "performer": party("Dr B", PROFESSIONALS, "hp-2") }]);
    for (caller, act) in [(&lab, &composed), (&lab, &performed), (&other, &composed)] {
        commit(&svc, ehr, Some(caller), act)
            .await
            .expect("a relayed act");
    }
    let mut found = Vec::new();
    for aql in queries("relay-issuers") {
        let mut rows = rows(&svc, aql).await;
        rows.sort_by_key(ToString::to_string);
        found.push(rows);
    }
    assert_eq!(
        found,
        [
            vec![json!([SENDERS, "device"]), json!([PROFESSIONALS, null])],
            // The first act names no performer.
            vec![json!([PROFESSIONALS, null]), json!([null, null])]
        ]
    );
}

/// The steps of the page, in its order: the origin `device`, then the list.
#[tokio::test]
async fn the_steps_of_the_page_lose_no_act() {
    let (db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let clinicians = typed(
        vital_signs(&example, party("Dr A", PROFESSIONALS, "hp-1"), "ward-7"),
        "practitioner",
    );
    let systems = of_the_system(&example);
    // A relay grant as a site has it, with no word of a device.
    let mut relay = writes(&template, &["relay"]);
    relay["credentials"]["items"]
        .as_array_mut()
        .expect("the terms")
        .retain(|item| {
            item.pointer("/name/defining_code/code_string")
                != Some(&json!("device_identifier_issuer"))
        });
    let device = writes(&template, &["device"]);
    let agent = system_client(&svc, "lab-relay", true, &[]).await;
    let (role, uid) = create(
        &svc,
        PartyKind::Role,
        &role_of(agent, std::slice::from_ref(&relay)),
    )
    .await;
    without_list(&db).await;

    // The first start of the candidate refuses nothing the relay stored before.
    let started = crate::fixtures::service_on(&db);
    let lab = system(&started, "lab-relay").await;
    for act in [&systems, &clinicians] {
        let committed = commit(&started, ehr, Some(&lab), act)
            .await
            .expect("nothing is lost at the first start");
        assert_eq!(committed.notices.professional_not_judged, 1);
    }

    let put = async |uid: &str, capabilities: &[Value]| {
        let mut write = WriteRequest::new(crate::typed_body::typed(&role_of(agent, capabilities)));
        write.lifecycle_state = Some("532".to_owned());
        write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
        let stored = Box::pin(svc.party_update(
            PartyKind::Role,
            object(role.to_string()),
            if_match(uid),
            write,
        ))
        .await
        .expect("the ROLE commits");
        stored.meta.as_ref().expect("a version").uid.clone()
    };
    // The list alone, without the first step, refuses what names no clinician.
    let uid = put(&uid, std::slice::from_ref(&relay)).await;
    let listed = crate::fixtures::service_on(&db);
    let lab = system(&listed, "lab-relay").await;
    unprocessable(
        commit(&listed, ehr, Some(&lab), &systems).await,
        "COMPOSITION.composer",
    );
    // The first step: the relay grant has no list yet.
    let uid = put(&uid, &[relay.clone(), device.clone()]).await;
    without_list(&db).await;
    let started = crate::fixtures::service_on(&db);
    let lab = system(&started, "lab-relay").await;
    for (act, notices) in [(&systems, 0), (&clinicians, 1)] {
        let committed = commit(&started, ehr, Some(&lab), act)
            .await
            .expect("nothing is lost beside the origin device");
        assert_eq!(committed.notices.professional_not_judged, notices);
    }

    // The last step, after it.
    put(&uid, &[relay, device]).await;
    let started = crate::fixtures::service_on(&db);
    assert_eq!(started.grants().unlisted_relays(jiff::Timestamp::now()), []);
    let lab = system(&started, "lab-relay").await;
    for act in [&systems, &clinicians] {
        let committed = commit(&started, ehr, Some(&lab), act)
            .await
            .expect("nothing is lost after the list");
        assert_eq!(committed.notices.professional_not_judged, 0);
    }
}

#[tokio::test]
async fn the_page_finds_what_stands_under_a_system() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab-relay", &template, &["device", "relay"]).await;
    let clinicians = vital_signs(&example, party("Dr A", PROFESSIONALS, "hp-1"), "ward-7");
    commit(&svc, ehr, Some(&lab), &clinicians)
        .await
        .expect("a clinician's act");
    let systems = commit(&svc, ehr, Some(&lab), &of_the_system(&example))
        .await
        .expect("an act of the system");
    let mut found = Vec::new();
    for aql in queries("relay-devices") {
        found.extend(rows(&svc, aql).await);
    }
    let [row] = found.as_slice() else {
        panic!("one document: {found:?}");
    };
    assert_eq!(row[0], json!(ehr.to_string()));
    assert_eq!(row[1], json!(systems.version_uid()));
    assert!(row[2].is_string(), "when it was stored: {row}");
}

/// One issuer can number people and devices; without a type nothing tells them
/// apart, so the version says that nobody judged it.
#[tokio::test]
async fn an_issuer_of_both_names_a_professional_by_the_type() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let mut both = writes(&template, &["device", "relay"]);
    both["credentials"]["items"]
        .as_array_mut()
        .expect("the terms")
        .push(crate::system_grants::named(
            "professional_identifier_issuer",
            &crate::system_grants::text(DEVICES),
        ));
    system_client(&svc, "lab", true, &[both]).await;
    let lab = system(&svc, "lab").await;
    let act = vital_signs(&example, party("One", DEVICES, "one"), "ward-7");
    for (act, notices) in [(typed(act.clone(), "practitioner"), 0), (act.clone(), 1)] {
        let committed = commit(&svc, ehr, Some(&lab), &act)
            .await
            .expect("an act of a professional");
        assert_eq!(committed.notices.professional_not_judged, notices);
    }
    unprocessable(
        commit(&svc, ehr, Some(&lab), &typed(act, "device")).await,
        "COMPOSITION.composer",
    );
}

/// What the patient composed, as RM common §Referring to Demographic Entities
/// from the Record names them, at no facility.
fn of_the_patient(example: &Value) -> Value {
    let mut act = example.clone();
    act["composer"] = json!({ "_type": "PARTY_SELF" });
    act["context"]
        .as_object_mut()
        .expect("a context")
        .remove("health_care_facility");
    act
}

/// What the mother of the patient composed.
fn of_a_representative(example: &Value) -> Value {
    let mut act = of_the_patient(example);
    act["composer"] = json!({ "_type": "PARTY_RELATED", "name": "R. Invented",
        "relationship": { "_type": "DV_CODED_TEXT", "value": "mother",
            "defining_code": { "_type": "CODE_PHRASE", "code_string": "10",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } } });
    act
}

/// The refusal of a commit as a `403`, its text.
fn forbidden(committed: Result<impl std::fmt::Debug, ferroehr::error::ServiceError>) -> String {
    let refused = committed.expect_err("a refusal");
    assert!(
        matches!(refused, ferroehr::error::ServiceError::Forbidden(_)),
        "{refused:?}"
    );
    format!("{refused:?}")
}

/// EHDS Art. 5: what a person or their representative inserts is told apart as
/// theirs.
#[tokio::test]
async fn a_person_grant_stores_what_the_patient_or_a_representative_inserted() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let portal = granted(&svc, "portal", &template, &["person"]).await;
    let relay = granted(&svc, "lab", &template, &["device", "relay"]).await;
    for act in [of_the_patient(&example), of_a_representative(&example)] {
        let committed = commit(&svc, ehr, Some(&portal), &act)
            .await
            .expect("an act of the person");
        assert_eq!(
            committed.notices,
            ferroehr::versioning::notice::CommitNotices::default()
        );
        let refused = forbidden(commit(&svc, ehr, Some(&relay), &act).await);
        assert!(refused.contains("whose origin is person"), "{refused}");
    }
    // The grant is for no professional's act.
    let clinicians = vital_signs(&example, party("Dr A", PROFESSIONALS, "hp-1"), "ward-7");
    forbidden(commit(&svc, ehr, Some(&portal), &clinicians).await);
}

#[tokio::test]
async fn a_facility_a_person_act_names_is_one_of_the_grant() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let portal = granted(&svc, "portal", &template, &["person"]).await;
    let at = |facility| vital_signs(&example, json!({ "_type": "PARTY_SELF" }), facility);
    commit(&svc, ehr, Some(&portal), &at("ward-7"))
        .await
        .expect("a facility of the grant");
    unprocessable(
        commit(&svc, ehr, Some(&portal), &at("elsewhere")).await,
        "EVENT_CONTEXT.health_care_facility",
    );
}

/// A professional performed what the patient composed: a relay stored it before
/// there was a grant of the origin `person`.
#[tokio::test]
async fn a_performer_who_is_a_professional_still_makes_a_relayed_act() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab", &template, &["relay"]).await;
    let mut act = vital_signs(&example, json!({ "_type": "PARTY_SELF" }), "ward-7");
    act["context"]["participations"] = json!([{ "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "performer" },
        "performer": party("Dr B", PROFESSIONALS, "hp-2") }]);
    commit(&svc, ehr, Some(&lab), &act)
        .await
        .expect("a performer of a listed issuer");
}

/// The type says whose identifier it is, also under an issuer the grant lists.
#[tokio::test]
async fn an_identifier_of_a_patient_or_a_representative_names_no_professional() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab-relay", &template, &["relay"]).await;
    let of = |issuer| vital_signs(&example, party("One", issuer, "Patient/one"), "ward-7");
    let mut stored = Vec::new();
    for kind in ["Patient", "RelatedPerson"] {
        let committed = commit(&svc, ehr, Some(&lab), &typed(of(PROFESSIONALS), kind))
            .await
            .expect("stored as before, with a notice");
        assert_eq!(committed.notices.person_named_as_professional, 1, "{kind}");
        assert_eq!(committed.notices.professional_not_judged, 0, "{kind}");
        let uid = committed.version_uid();
        let (notices, _) = svc
            .composition_notices(ehr, uid.parse().expect("a version uid"))
            .await
            .expect("the notices of the version");
        assert_eq!(
            notices,
            [Notice::PersonNamedAsProfessional { counted: true }]
        );
        stored.push(json!(uid));
        unprocessable(
            commit(&svc, ehr, Some(&lab), &typed(of(SENDERS), kind)).await,
            "COMPOSITION.composer",
        );
    }
    let committed = commit(
        &svc,
        ehr,
        Some(&lab),
        &typed(of(PROFESSIONALS), "Practitioner"),
    )
    .await
    .expect("a professional's act");
    assert_eq!(committed.notices.person_named_as_professional, 0);

    let mut found = Vec::new();
    for aql in queries("relay-persons") {
        found.extend(rows(&svc, aql).await);
    }
    let mut documents: Vec<Value> = found.iter().map(|row| row[1].clone()).collect();
    documents.sort_by_key(ToString::to_string);
    stored.sort_by_key(ToString::to_string);
    assert_eq!(documents, stored, "the page finds each and no other");
}
