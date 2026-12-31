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
use ferroehr::error::refusal::Invalid;
use ferroehr::service::FerroEhrService;
use ferroehr::service::definition::load::{Loaded, SourceFormat};
use ferroehr::service::demographic::default_definitions::Seeded;
use ferroehr::service::demographic::template::TemplateFit;
use ferroehr::service::demographic::types::PartyKind;

use crate::patient_index::{NATIONAL, PATIENT, identifier, patient, revise};
use crate::policy_fixtures::{as_admin, create, granting, of_client};
use crate::policy_parties::{self, AGENT, body, mapped};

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

/// The id of the `ROLE` a system performs.
const SYSTEM_CLIENT: &str = "openEHR-DEMOGRAPHIC-ROLE.system_client.v1.0.0";

/// The text of that `ROLE` from v6.0.0-rc18 to v6.0.0-rc21, which has no place for
/// the issuers of the professionals a relay names.
const BEFORE_PROFESSIONAL_ISSUERS: &str =
    include_str!("former_definitions/system_client.v1.0.0-rc18.adls");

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

/// Each access role and the system agent this release ships, by its id, with the
/// text the release candidates up to v6.0.0-rc17 shipped, which states no
/// occurrences for the name.
fn unbounded_names() -> Vec<(&'static str, String)> {
    ferroehr::party_binding::policy::DEFINITIONS
        .iter()
        .filter_map(|(file, text)| {
            let id = file.strip_suffix(".adls")?;
            let text = if id == SYSTEM_CLIENT {
                BEFORE_PROFESSIONAL_ISSUERS
            } else {
                text
            };
            let (before, after) = text.split_once("PARTY_IDENTITY[")?;
            let after = after.replacen(" occurrences matches {0..1}", "", 1);
            Some((id, format!("{before}PARTY_IDENTITY[{after}")))
        })
        .collect()
}

/// `role`, which relays what people did, as one that sends what its own device
/// measured: the text before the list of professional issuers takes that too.
fn of_a_device(role: &Value) -> Value {
    let text = [
        ("\"id20\"", "\"id14\""),
        (
            "\"professional_identifier_issuer\"",
            "\"device_identifier_issuer\"",
        ),
        ("\"relay\"", "\"device\""),
    ]
    .iter()
    .fold(role.to_string(), |text, (relay, device)| {
        assert!(text.contains(relay), "the example role holds {relay}");
        text.replace(relay, device)
    });
    serde_json::from_str(&text).expect("the role parses")
}

/// A second name is refused once the present text is stored. A role and an agent
/// that hold two already stay readable, and the role keeps what it grants until
/// its next version, which states one.
#[tokio::test]
async fn an_access_role_and_the_agent_take_one_name() {
    let (db, svc) = mapped().await;
    let former = unbounded_names();
    assert_eq!(former.len(), 6, "the agent and five versions of a role");
    for (id, text) in &former {
        sqlx::query("UPDATE adl2_artefact SET adl = $2 WHERE hrid = $1")
            .bind(id)
            .bind(text)
            .execute(&db.pool())
            .await
            .expect("the store of a former release");
    }
    let named_twice = |mut body: Value| {
        let name = body["identities"][0].clone();
        body["identities"]
            .as_array_mut()
            .expect("the names")
            .push(name);
        body
    };
    let one_name = body("agent", &[]);
    let agent = named_twice(one_name.clone());
    let (agent_vo, agent_uid) =
        policy_parties::as_admin(policy_parties::create(&svc, PartyKind::Agent, &agent))
            .await
            .expect("the former text takes two names");
    let one_role = of_a_device(&body("system-client-role", &[(AGENT, agent_vo)]));
    let role = named_twice(one_role.clone());
    let (role_vo, role_uid) =
        policy_parties::as_admin(policy_parties::create(&svc, PartyKind::Role, &role))
            .await
            .expect("the former text takes two names");
    let granted = of_client(&svc, "lab-relay").await.grants().len();
    assert!(granted > 0, "the role grants");

    let seeded = svc
        .seed_default_definitions()
        .await
        .expect("the next boot seeds");
    for (id, _) in &former {
        assert!(
            seeded.contains(&Seeded::Replaced(format!("{id}.adls"))),
            "{id}: {seeded:?}"
        );
    }

    for (kind, vo, uid, two, one) in [
        (PartyKind::Agent, agent_vo, agent_uid, agent, one_name),
        (PartyKind::Role, role_vo, role_uid, role, one_role),
    ] {
        let read = as_admin(svc.party_get(kind, crate::fixtures::at(&uid), None))
            .await
            .map(|(read, _)| read)
            .expect("the stored party reads")
            .into_value_response()
            .expect("the stored body parses")
            .body;
        assert_eq!(read["identities"], two["identities"], "as it was");
        assert_eq!(of_client(&svc, "lab-relay").await.grants().len(), granted);
        let update = |body: Value| {
            let (svc, uid) = (&svc, &uid);
            async move {
                policy_parties::as_admin(policy_parties::update(svc, kind, vo, uid, &body)).await
            }
        };
        let refused = update(two).await.expect_err("a second name is refused");
        assert!(
            matches!(
                &refused,
                ServiceError::Unprocessable {
                    kind: Invalid::Content,
                    ..
                }
            ),
            "a party that breaks its template is refused as content: {refused:?}"
        );
        let said = refused.message();
        assert!(
            said.contains("/identities[") && said.contains("found 2, expected at most 1"),
            "{refused:?}"
        );
        update(one).await.expect("one name is taken");
    }
}

/// A store of v6.0.0-rc21 takes the list of a relay grant once the next release
/// started on it, and not before (#8589).
#[tokio::test]
async fn a_relay_grant_lists_its_issuers_after_the_first_start() {
    let (db, svc) = mapped().await;
    sqlx::query("UPDATE adl2_artefact SET adl = $2 WHERE hrid = $1")
        .bind(SYSTEM_CLIENT)
        .bind(BEFORE_PROFESSIONAL_ISSUERS)
        .execute(&db.pool())
        .await
        .expect("the store of v6.0.0-rc21");
    let agent = body("agent", &[]);
    let (agent_vo, _) =
        policy_parties::as_admin(policy_parties::create(&svc, PartyKind::Agent, &agent))
            .await
            .expect("the AGENT commits");
    let role = body("system-client-role", &[(AGENT, agent_vo)]);
    policy_parties::as_admin(policy_parties::create(&svc, PartyKind::Role, &role))
        .await
        .expect_err("the former text has no place for the list");
    svc.seed_default_definitions()
        .await
        .expect("the next boot seeds");
    policy_parties::as_admin(policy_parties::create(&svc, PartyKind::Role, &role))
        .await
        .expect("the present text has one");
}

/// The record of the former texts holds each of them, under a definition this
/// release carries and never the text it carries now.
#[test]
fn the_record_of_former_texts_is_the_texts_former_releases_shipped() {
    let record = include_str!("../../../../deploy/definitions/former.sha256");
    let line = |text: &str, id: &str| {
        let digest = crate::access_log_store::sha256_hex(text);
        format!("{digest}  {id}.adls")
    };
    let expected: Vec<String> = FORMER
        .iter()
        .map(|(_, text)| *text)
        .chain([BEFORE_BINDINGS])
        .map(|text| line(text, PATIENT))
        .chain([line(BEFORE_PROFESSIONAL_ISSUERS, SYSTEM_CLIENT)])
        .chain(unbounded_names().iter().map(|(id, text)| line(text, id)))
        .collect();
    let sorted = |mut lines: Vec<String>| {
        lines.sort_unstable();
        lines
    };
    assert_eq!(
        sorted(record.lines().map(str::to_owned).collect()),
        sorted(expected)
    );
    let present = ferroehr::party_binding::policy::DEFINITIONS
        .iter()
        .map(|(_, text)| *text)
        .chain([shipped()]);
    for text in present {
        assert!(!record.contains(&crate::access_log_store::sha256_hex(text)));
    }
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
