// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every way a party's version takes an access away is a line of the journal of
//! withdrawals, and is in force again after a restore (#8361). No specification
//! governs a restore: our own design.

use std::sync::Arc;

use ferroehr::db::domain::DomainPools;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::service::demographic::rekey::BindingKey;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::system_log::access_context::with_roles;
use ferroehr::withdrawals::access::{PartyAccess, PartyContent, Sealed, State};
use ferroehr::withdrawals::store::Store;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_eval_examples::person;
use crate::admin_fixture::repository;
use crate::journal_replay::{begun, changed, journal, lost, newest, opened, replayed, standings};
use crate::party_binding_source::{LOGIN, mapping, professional};
use crate::pmir_operator::operator;
use crate::policy_fixtures::{ADMIN, agent, capability, create, delete, granting, role, scope};
use crate::withdrawals::Place;

const COMPLETE: &str = "532";
const INACTIVE: &str = "800";

/// The lifecycle state the line says that `store` wrote since it was last asked; `None`
/// for no line.
async fn line(store: &Store, place: &Place) -> Option<String> {
    let copied = store.copy().await.expect("copied");
    (copied > 0).then(|| access(&newest(place, "party")).lifecycle_state)
}

fn access(line: &Sealed) -> PartyAccess {
    let State::Party(access) = &line.state else {
        panic!("a party");
    };
    access.clone()
}

/// `body` with the `ROLE`s `roles` listed (RM demographic, `ACTOR.roles`).
fn performing(mut body: Value, roles: &[VoId]) -> Value {
    let refs: Vec<Value> = roles
        .iter()
        .map(|role| {
            json!({ "_type": "PARTY_REF", "namespace": "demographic", "type": "ROLE",
                    "id": { "_type": "HIER_OBJECT_ID", "value": role.to_string() } })
        })
        .collect();
    body["roles"] = Value::Array(refs);
    body
}

/// The table: each change of a party that takes an access away, or gives one back
/// that a replay must not take, leaves a line. A change of a name leaves none.
#[tokio::test]
async fn each_way_a_party_loses_an_access_is_a_line() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let store = begun(&party, &place, "party").await;
    let doctor = person("Dr Nobody", &[]);
    let (holder, uid) = create(&svc, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    let grant = capability("data_origin", &[scope("origin", "pacs.example")]);
    let (played, role_uid) = create(&svc, PartyKind::Role, &role(holder, &[grant]))
        .await
        .expect("the role commits");
    let system = agent("a-client");
    let (_, agent_uid) = create(&svc, PartyKind::Agent, &system)
        .await
        .expect("the agent commits");
    assert_eq!(
        line(&store, &place).await,
        None,
        "a first version ends none"
    );

    let person_steps = [
        ("another name", person("Dr Somebody", &[]), COMPLETE, None),
        (
            "a role it plays",
            performing(doctor.clone(), &[played]),
            COMPLETE,
            Some(COMPLETE),
        ),
        ("no role any more", doctor.clone(), COMPLETE, Some(COMPLETE)),
        ("set inactive", doctor.clone(), INACTIVE, Some(INACTIVE)),
        ("active again", doctor.clone(), COMPLETE, Some(COMPLETE)),
    ];
    let agent_steps = [
        (
            "another client",
            agent("b-client"),
            COMPLETE,
            Some(COMPLETE),
        ),
        ("set inactive", agent("b-client"), INACTIVE, Some(INACTIVE)),
        ("active again", agent("b-client"), COMPLETE, Some(COMPLETE)),
    ];
    let role_steps = [(
        "another capability",
        role(
            holder,
            &[capability("data_origin", &[scope("origin", "lab.example")])],
        ),
        COMPLETE,
        Some(COMPLETE),
    )];
    for (kind, mut uid, steps) in [
        (PartyKind::Person, uid, person_steps.as_slice()),
        (PartyKind::Agent, agent_uid, agent_steps.as_slice()),
        (PartyKind::Role, role_uid, role_steps.as_slice()),
    ] {
        for (what, body, state, told) in steps {
            uid = changed(&svc, (kind, &uid), body, state).await;
            assert_eq!(
                line(&store, &place).await.as_deref(),
                *told,
                "{kind:?}: {what}"
            );
        }
        delete(&svc, kind, &uid).await;
        let told = line(&store, &place).await;
        assert_eq!(told.as_deref(), Some("523"), "{kind:?}: deleted");
    }
}

/// The live binding keys of `person`.
async fn keys(party: &PgPool, person: VoId) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT value FROM party.binding_identifier \
          WHERE party_id = $1 AND selector = 'key' AND retired_at IS NULL",
    )
    .bind(person.0)
    .fetch_all(party)
    .await
    .expect("the keys read")
}

/// A login that was taken from a person after the backup, because it was lost or
/// bound to the wrong one, binds nobody after the replay.
#[tokio::test]
async fn a_login_that_was_replaced_does_not_come_back() {
    let db = testkit::db().await.expect("testkit database");
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let pools = DomainPools::from_shared(&db.pool());
    let svc = FerroEhrService::new(&pools).with_binding_mapping(mapping().with_admin_role(ADMIN));
    let (stolen, fresh) = (
        "8d9e0f1a-2b3c-4d4e-9f5a-6b7c8d9e0f1a",
        "9e0f1a2b-3c4d-4e5f-8a6b-7c8d9e0f1a2b",
    );
    let (person, _) = professional(&svc, stolen).await;
    let place = Place::new();
    begun(&pools.party, &place, "party").await;
    let stores = [Store::new(
        pools.party.clone(),
        Arc::new(journal(&place, "party")),
        Arc::new(mapping()),
    )];
    let rekeyed = async |value: &str| {
        let key = BindingKey {
            issuer: LOGIN.to_owned(),
            value: value.to_owned(),
        };
        with_roles(vec![ADMIN.to_owned()], svc.rekey_party(person, key))
            .await
            .expect("re-keyed");
        stores[0].copy().await.expect("copied");
    };
    rekeyed(fresh).await;
    let line = newest(&place, "party");
    let Some(PartyContent::Person(kept)) = access(&line).content else {
        panic!("the line says what is in force");
    };
    let logins: Vec<&str> = kept.bound.iter().map(|one| one.id.as_str()).collect();
    assert!(logins.contains(&fresh) && !logins.contains(&stolen));
    rekeyed(stolen).await;

    lost(&pools.party, &journal(&place, "party"), vec![line]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    assert_eq!(keys(&pools.party, person).await, [fresh]);
}

/// A client id that was taken from an `AGENT` binds no client after the replay.
#[tokio::test]
async fn a_client_that_was_replaced_does_not_come_back() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let (system, uid) = create(&svc, PartyKind::Agent, &agent("a-client"))
        .await
        .expect("the agent commits");
    let stores = [begun(&party, &place, "party").await];
    let uid = changed(&svc, (PartyKind::Agent, &uid), &agent("b-client"), COMPLETE).await;
    stores[0].copy().await.expect("copied");
    let line = newest(&place, "party");
    changed(&svc, (PartyKind::Agent, &uid), &agent("a-client"), COMPLETE).await;
    stores[0]
        .copy()
        .await
        .expect("the backup holds the old client");

    lost(&party, &journal(&place, "party"), vec![line]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let clients: Vec<String> =
        sqlx::query_scalar("SELECT client_id FROM party.binding_client WHERE party_id = $1")
            .bind(system.0)
            .fetch_all(&party)
            .await
            .expect("the clients read");
    assert_eq!(clients, ["b-client"]);
}

/// Somebody who was set inactive and came back before the loss can work.
#[tokio::test]
async fn who_was_made_active_again_is_not_locked_out() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let doctor = person("Dr Nobody", &[]);
    let (holder, uid) = create(&svc, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    let stores = [begun(&party, &place, "party").await];
    let backup = crate::withdrawals::head(&party).await;
    let left = changed(&svc, (PartyKind::Person, &uid), &doctor, INACTIVE).await;
    stores[0].copy().await.expect("copied");
    changed(&svc, (PartyKind::Person, &left), &doctor, COMPLETE).await;
    stores[0].copy().await.expect("copied");
    restored(&party, backup).await;
    let done = standings(&replayed(&svc, &stores).await);
    assert_eq!(done.len(), 1, "the newest line of the person alone");
    let state: String =
        sqlx::query_scalar("SELECT lifecycle_state FROM party.vo_head WHERE vo_id = $1")
            .bind(holder.0)
            .fetch_one(&party)
            .await
            .expect("the person reads");
    assert_eq!(state, COMPLETE);
}

/// Puts the notes of the party store back to `backup`, as a restore does.
async fn restored(party: &PgPool, (number, digest): (i64, String)) {
    sqlx::query("DELETE FROM withdrawal WHERE waits OR number > $1")
        .bind(number)
        .execute(party)
        .await
        .expect("the later notes are gone");
    sqlx::query("UPDATE withdrawal_head SET number = $1, digest = $2")
        .bind(number)
        .bind(digest)
        .execute(party)
        .await
        .expect("the head is back");
}

/// Two processes on one journal: the one that compares finds no line it does not
/// know while the other writes them.
#[tokio::test]
async fn a_process_that_compares_while_another_copies_sees_no_restore() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let writes = begun(&pool, &place, "clinical").await;
    let compares = opened(&pool, &place, "clinical");
    let writing = async {
        for objects in [true, false].repeat(12) {
            svc.set_research_objection(ehr, objects, None)
                .await
                .expect("noted");
            writes.copy().await.expect("copied");
        }
    };
    let comparing = async {
        for _ in 0..40 {
            let standing = compares.standing().await.expect("compares");
            assert_eq!(standing, ferroehr::withdrawals::store::Standing::Even);
        }
    };
    tokio::join!(writing, comparing);
}

/// Once a person ended the journal no act is refused for it, none leaves a note, and what
/// was noted goes. A store that begins again needs a person's word.
#[tokio::test]
async fn a_journal_that_was_ended_holds_up_nothing_and_leaves_a_gap() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    store.set_refusing(true).await.expect("the disk is full");
    svc.set_research_objection(ehr, true, None)
        .await
        .expect_err("refused while the journal cannot be written");
    let ended = svc.end_journal(&operator()).await.expect("ended");
    assert!(ended);
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("nothing waits for a journal");
    let notes: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM clinical.withdrawal) \
              + (SELECT count(*) FROM clinical.withdrawal_note)",
    )
    .fetch_one(&pool)
    .await
    .expect("a count");
    assert_eq!(notes, 0, "nobody would empty them");
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, ferroehr::withdrawals::store::Standing::NotBegun);
}

/// GDPR Art. 5(1)(f): whoever has the files and a list of EHR ids learns of no erasure.
#[tokio::test]
async fn an_erased_record_is_not_known_by_the_open_part_of_its_line() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    svc.admin_ehr_delete(ehr).await.expect("erased");
    store.copy().await.expect("copied");
    let lines = journal(&place, "clinical").read(1).expect("it reads");
    let line = lines.last().expect("a line");
    assert_eq!(
        line.sealed.as_ref().map(|sealed| sealed.object),
        Some(ehr.0)
    );
    let open = &line.open;
    assert_eq!(
        open.id.get_version_num(),
        4,
        "a random name, as every other"
    );
    let deleted: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT deleted_at FROM clinical.ehr_deletion WHERE ehr_id = $1")
            .bind(ehr.0)
            .fetch_one(&pool)
            .await
            .expect("the register reads");
    assert_ne!(
        open.at,
        deleted.to_jiff(),
        "nor the instant of the register"
    );
}

/// `agent` with its client id in `identities`, where a client is found as well.
fn known_by(client: &str) -> Value {
    let mut body = agent(client);
    let details = body["details"].take();
    body.as_object_mut().expect("an object").remove("details");
    body["identities"] = json!([{
        "_type": "PARTY_IDENTITY",
        "archetype_node_id": "at0100",
        "name": { "_type": "DV_TEXT", "value": "client" },
        "details": details,
    }]);
    body
}

/// A client id is found in `identities` as well as in `details`, so it is in the line
/// and the one of the backup goes.
#[tokio::test]
async fn a_client_in_the_identities_does_not_come_back() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let (system, uid) = create(&svc, PartyKind::Agent, &known_by("a-client"))
        .await
        .expect("the agent commits");
    let stores = [begun(&party, &place, "party").await];
    let uid = changed(
        &svc,
        (PartyKind::Agent, &uid),
        &known_by("b-client"),
        COMPLETE,
    )
    .await;
    stores[0].copy().await.expect("copied");
    let line = newest(&place, "party");
    changed(
        &svc,
        (PartyKind::Agent, &uid),
        &known_by("a-client"),
        COMPLETE,
    )
    .await;
    stores[0]
        .copy()
        .await
        .expect("the backup holds the old client");

    lost(&party, &journal(&place, "party"), vec![line]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    assert_eq!(clients(&party, system).await, ["b-client"]);
}

async fn clients(party: &PgPool, system: VoId) -> Vec<String> {
    sqlx::query_scalar("SELECT client_id FROM party.binding_client WHERE party_id = $1")
        .bind(system.0)
        .fetch_all(party)
        .await
        .expect("the clients read")
}

/// RM common master06 §Version Lifecycle: the backup lacks the versions between, so the
/// replay goes in one step where the lost server went in several.
#[tokio::test]
async fn a_replay_reaches_any_lifecycle_state_from_any_other() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let stores = [begun(&party, &place, "party").await];
    let steps = [
        (vec![], ("801", "b-client")),
        (vec![INACTIVE], (INACTIVE, "b-client")),
        (vec!["553", "801"], (COMPLETE, "a-client")),
        (vec!["553", "801"], (INACTIVE, "b-client")),
    ];
    for (backup, (state, client)) in steps {
        let (system, mut uid) = create(&svc, PartyKind::Agent, &agent("a-client"))
            .await
            .expect("the agent commits");
        for held in &backup {
            uid = changed(&svc, (PartyKind::Agent, &uid), &agent("a-client"), held).await;
        }
        stores[0].copy().await.expect("copied");
        let mut now = stores[0].now(system.0).await.expect("it reads");
        let State::Party(access) = &mut now else {
            panic!("a party");
        };
        state.clone_into(&mut access.lifecycle_state);
        let Some(PartyContent::Other(text)) = &mut access.content else {
            panic!("its content");
        };
        *text = text.replace("a-client", client);
        let line = Sealed {
            object: system.0,
            state: now,
        };
        lost(&party, &journal(&place, "party"), vec![line]).await;
        let plan = replayed(&svc, &stores).await;
        assert_eq!(standings(&plan), [Standing::Done], "{backup:?} to {state}");
        svc.physical_party_delete(system).await.expect("erased");
        stores[0].copy().await.expect("copied");
    }
}

/// The client of one goes to another: the line of the second comes first, and the one
/// run ends both.
#[tokio::test]
async fn an_identifier_that_went_to_another_is_moved_in_one_run() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let mut systems = Vec::new();
    for client in ["a-client", "b-client"] {
        let made = create(&svc, PartyKind::Agent, &agent(client)).await;
        systems.push(made.expect("the agent commits").0);
    }
    let stores = [begun(&party, &place, "party").await];
    let mut lines = Vec::new();
    for (system, old, new) in [
        (systems[1], "b-client", "a-client"),
        (systems[0], "a-client", "c-client"),
    ] {
        let mut state = stores[0].now(system.0).await.expect("it reads");
        if let State::Party(PartyAccess {
            content: Some(PartyContent::Other(text)),
            ..
        }) = &mut state
        {
            *text = text.replace(old, new);
        }
        let object = system.0;
        lines.push(Sealed { object, state });
    }
    lost(&party, &journal(&place, "party"), lines).await;
    let plan = replayed(&svc, &stores).await;
    assert_eq!(standings(&plan), [Standing::Done; 2]);
    assert_eq!(clients(&party, systems[0]).await, ["c-client"]);
    assert_eq!(clients(&party, systems[1]).await, ["a-client"]);
}
