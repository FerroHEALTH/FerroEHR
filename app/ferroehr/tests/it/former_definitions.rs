// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A store that holds the text a former release shipped under the id of a
//! default definition takes the one this release ships at its next boot (#8399).
//!
//! `former_definitions/` holds those texts as each release had them. A text of a
//! deployment's own is never touched. No openEHR spec governs seeding
//! definitions: our own design. Every patient is invented.

use serde_json::{Value, json};

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::definition::load::{Loaded, SourceFormat};
use ferroehr::service::demographic::default_definitions::Seeded;
use ferroehr::service::demographic::template::TemplateFit;
use ferroehr::service::demographic::types::PartyKind;

use crate::patient_index::{NATIONAL, PATIENT, identifier, patient, revise};
use crate::policy_fixtures::{as_admin, create, granting};

/// Each text a former release shipped that has no place for a death, with the
/// release that began to.
const FORMER: [(&str, &str); 2] = [
    (
        "v6.0.0-rc1",
        include_str!("former_definitions/patient.v3.0.0-rc1.adls"),
    ),
    (
        "v6.0.0-rc10",
        include_str!("former_definitions/patient.v3.0.0-rc10.adls"),
    ),
];

/// The text of v6.0.0-rc17, which has a place for a death and says nothing of
/// what its sex codes mean.
const BEFORE_BINDINGS: &str = include_str!("former_definitions/patient.v3.0.0-rc17.adls");

/// A replica over `db`, before its boot seeds the definitions.
fn replica(db: &testkit::TestDb) -> FerroEhrService {
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
}

/// The default definition of a patient this release ships.
fn shipped() -> &'static str {
    let file = format!("{PATIENT}.adls");
    ferroehr::party_binding::shipped::DEFINITIONS
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, text)| *text)
        .expect("the patient definition ships")
}

fn element(id: &str, value: &Value) -> Value {
    json!({ "_type": "ELEMENT", "archetype_node_id": id,
            "name": { "_type": "DV_TEXT", "value": id }, "value": value })
}

/// A patient of whose death nothing is said.
fn known() -> Value {
    patient("Ada Voorbeeld", &[identifier(NATIONAL, "SYN-1", "NN")], &[])
}

/// A patient whose record says what `items` say of their death.
fn deceased(items: &[Value]) -> Value {
    let mut body = known();
    let death = json!({ "_type": "CLUSTER", "archetype_node_id": "id67",
        "name": { "_type": "DV_TEXT", "value": "Death data" }, "items": items });
    body["details"]["items"]
        .as_array_mut()
        .expect("the details have items")
        .push(death);
    body
}

fn died() -> Value {
    element("id68", &json!({ "_type": "DV_BOOLEAN", "value": true }))
}

/// How `body` fits the patient definition, asked as a request asks it: after the
/// read of the revisions every request makes first.
async fn fit(svc: &FerroEhrService, body: &Value) -> Result<TemplateFit, ServiceError> {
    svc.confirm_policy(true, true)
        .await
        .expect("the policy heads");
    svc.party_template_fit(body, PATIENT).await
}

/// What the seed of `svc` did with the patient definition.
async fn seeded(svc: &FerroEhrService) -> Seeded {
    let file = format!("{PATIENT}.adls");
    svc.seed_default_definitions()
        .await
        .expect("a boot seeds the default definitions")
        .into_iter()
        .find(|seeded| match seeded {
            Seeded::Stored(id) => id == PATIENT,
            Seeded::Kept(name) | Seeded::Replaced(name) => *name == file,
        })
        .expect("the patient definition is seeded")
}

/// Stores `text` as the patient definition of `svc`.
async fn holds(svc: &FerroEhrService, text: &str) {
    svc.definition_load(SourceFormat::Adl2, text)
        .await
        .expect("the text is stored");
}

/// A patient of the former release stays valid, and takes a death from the next
/// boot on, at a server that had compiled the former text too.
#[tokio::test]
async fn a_store_of_each_former_release_takes_the_present_text() {
    for (release, text) in FORMER {
        let db = testkit::db().await.expect("testkit database");
        let booting = granting(replica(&db)).await;
        sqlx::query("UPDATE adl2_artefact SET adl = $2 WHERE hrid = $1")
            .bind(PATIENT)
            .bind(text)
            .execute(&db.pool())
            .await
            .expect("the store of the former release");
        let running = replica(&db);
        let before = known();
        for svc in [&booting, &running] {
            fit(svc, &deceased(&[died()]))
                .await
                .expect_err("the former text has no place for a death");
        }
        let (vo, uid) = create(&booting, PartyKind::Person, &before)
            .await
            .expect("a patient of the former release");

        assert_eq!(
            seeded(&booting).await,
            Seeded::Replaced(format!("{PATIENT}.adls")),
            "{release}"
        );
        assert_eq!(
            booting
                .definition_load(SourceFormat::Adl2, shipped())
                .await
                .expect("the present text is stored"),
            Loaded::Unchanged(PATIENT.to_owned()),
            "{release}"
        );
        for svc in [&booting, &running] {
            for body in [&before, &deceased(&[died()])] {
                assert_eq!(
                    fit(svc, body).await.expect("the present text takes it"),
                    TemplateFit::Complete,
                    "{release}"
                );
            }
        }
        let read = as_admin(booting.party_get(PartyKind::Person, crate::fixtures::at(&uid), None))
            .await
            .map(|(read, _)| read)
            .expect("the patient reads")
            .into_value_response()
            .expect("the stored body parses")
            .body;
        assert_eq!(read["details"], before["details"], "{release}: as it was");
        revise(&booting, vo, &uid, &deceased(&[died()])).await;
        assert_eq!(
            seeded(&booting).await,
            Seeded::Kept(format!("{PATIENT}.adls")),
            "{release}: the next boot changes nothing"
        );
    }
}

/// A deployment that changed the text under the id keeps its own.
#[tokio::test]
async fn a_text_the_deployment_changed_is_kept() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db);
    let (_, former) = FORMER[0];
    let own = former.replace("The date the patient was born.", "The day of birth.");
    assert_ne!(own, former, "the text is changed");
    holds(&svc, &own).await;
    assert_eq!(seeded(&svc).await, Seeded::Kept(format!("{PATIENT}.adls")));
    assert_eq!(
        svc.definition_load(SourceFormat::Adl2, &own)
            .await
            .expect("the deployment's text is stored"),
        Loaded::Unchanged(PATIENT.to_owned())
    );
}

/// Of two servers that boot together over one store, one replaces the text and
/// the other finds it replaced.
#[tokio::test]
async fn two_servers_that_boot_together_replace_the_text_once() {
    let db = testkit::db().await.expect("testkit database");
    let (one, other) = (replica(&db), replica(&db));
    holds(&one, FORMER[1].1).await;
    let (first, second) = tokio::join!(seeded(&one), seeded(&other));
    let replaced = [&first, &second]
        .into_iter()
        .filter(|seeded| matches!(seeded, Seeded::Replaced(_)))
        .count();
    assert_eq!(replaced, 1, "{first:?} and {second:?}");
    for svc in [&one, &other] {
        assert_eq!(
            fit(svc, &deceased(&[died()]))
                .await
                .expect("both servers use the present text"),
            TemplateFit::Complete
        );
    }
}

/// The record of the former texts holds each of them, under a definition this
/// release carries and never the text it carries now.
#[test]
fn the_record_of_former_texts_is_the_texts_former_releases_shipped() {
    let record = include_str!("../../../../deploy/definitions/former.sha256");
    let expected: Vec<String> = FORMER
        .iter()
        .map(|(_, text)| *text)
        .chain([BEFORE_BINDINGS])
        .map(|text| {
            format!(
                "{}  {PATIENT}.adls",
                crate::access_log_store::sha256_hex(text)
            )
        })
        .collect();
    assert_eq!(record.lines().collect::<Vec<_>>(), expected);
    assert!(!record.contains(&crate::access_log_store::sha256_hex(shipped())));
}

/// A death with its time, with its day alone, and with no date at all fits; a
/// date that says nothing of whether the patient died does not.
#[tokio::test]
async fn a_patient_holds_a_death_as_far_as_it_is_known() {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(replica(&db)).await;
    let on = |class: &str, value: &str| element("id69", &json!({ "_type": class, "value": value }));
    let source = element(
        "id70",
        &json!({ "_type": "DV_CODED_TEXT", "value": "Registry",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": "at54" } }),
    );
    for items in [
        vec![died()],
        vec![died(), on("DV_DATE", "2026-12-01")],
        vec![
            died(),
            on("DV_DATE_TIME", "2026-12-01T10:30:00+01:00"),
            source,
        ],
    ] {
        let body = deceased(&items);
        let (_, uid) = create(&svc, PartyKind::Person, &body)
            .await
            .expect("the patient commits");
        let read = as_admin(svc.party_get(PartyKind::Person, crate::fixtures::at(&uid), None))
            .await
            .map(|(read, _)| read)
            .expect("the patient reads")
            .into_value_response()
            .expect("the stored body parses")
            .body;
        assert_eq!(read["details"], body["details"]);
    }
    let undecided = deceased(&[on("DV_DATE", "2026-12-01")]);
    let refused = fit(&svc, &undecided).await;
    assert!(
        !matches!(refused, Ok(TemplateFit::Complete)),
        "a date alone does not say that the patient died: {refused:?}"
    );
}

/// A store of the last release takes the text that says what the sex codes
/// mean, and a patient committed before it stays as it is (#8369).
#[tokio::test]
async fn a_store_of_the_last_release_learns_what_the_sex_codes_mean() {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(replica(&db)).await;
    sqlx::query("UPDATE adl2_artefact SET adl = $2 WHERE hrid = $1")
        .bind(PATIENT)
        .bind(BEFORE_BINDINGS)
        .execute(&db.pool())
        .await
        .expect("the store of the former release");
    let mut body = known();
    body["details"]["items"]
        .as_array_mut()
        .expect("the details have items")
        .push(element(
            "id5",
            &json!({ "_type": "DV_CODED_TEXT", "value": "Female",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                    "code_string": "at11" } }),
        ));
    let (vo, uid) = create(&svc, PartyKind::Person, &body)
        .await
        .expect("a patient of the former release");
    assert_eq!(
        seeded(&svc).await,
        Seeded::Replaced(format!("{PATIENT}.adls"))
    );
    assert_eq!(
        fit(&svc, &body).await.expect("the present text takes it"),
        TemplateFit::Complete
    );
    revise(&svc, vo, &uid, &body).await;
}
