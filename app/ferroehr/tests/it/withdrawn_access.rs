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
use ferroehr::withdrawals::journal::{Journal, State};
use ferroehr::withdrawals::store::Store;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_eval_examples::person;
use crate::admin_fixture::repository;
use crate::journal_replay::{begun, changed, journal, lost, newest, replayed, standings};
use crate::party_binding_source::{LOGIN, mapping, professional};
use crate::policy_fixtures::{ADMIN, agent, capability, create, delete, granting, role, scope};
use crate::withdrawals::Place;

const COMPLETE: &str = "532";
const INACTIVE: &str = "800";

/// The kind of the line `store` wrote since it was last asked; `None` for none.
async fn line(store: &Store, place: &Place) -> Option<String> {
    let copied = store.copy().await.expect("copied");
    (copied > 0).then(|| newest(place, "party").kind)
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
            Some("party_changed"),
        ),
        (
            "no role any more",
            doctor.clone(),
            COMPLETE,
            Some("party_changed"),
        ),
        (
            "set inactive",
            doctor.clone(),
            INACTIVE,
            Some("party_inactive"),
        ),
        (
            "active again",
            doctor.clone(),
            COMPLETE,
            Some("party_changed"),
        ),
    ];
    let agent_steps = [
        (
            "another client",
            agent("b-client"),
            COMPLETE,
            Some("party_changed"),
        ),
        (
            "set inactive",
            agent("b-client"),
            INACTIVE,
            Some("party_inactive"),
        ),
        (
            "active again",
            agent("b-client"),
            COMPLETE,
            Some("party_changed"),
        ),
    ];
    let role_steps = [(
        "another capability",
        role(
            holder,
            &[capability("data_origin", &[scope("origin", "lab.example")])],
        ),
        COMPLETE,
        Some("party_changed"),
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
        assert_eq!(told.as_deref(), Some("party_deleted"), "{kind:?}: deleted");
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
    let stores = [begun(&pools.party, &place, "party").await];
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
    assert_eq!(line.kind, "party_changed");
    let Some(State::Version {
        content: Some(kept),
        ..
    }) = &line.state
    else {
        panic!("the line says what is in force");
    };
    assert!(!kept.contains("identities"), "the journal names nobody");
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
    sqlx::query("DELETE FROM withdrawal WHERE number IS NULL OR number > $1")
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
    let compares = Store::new(pool.clone(), Arc::new(journal(&place, "clinical")));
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

/// Without `[recovery]` no act is refused for a journal, none leaves a note, and
/// what was noted goes; the store keeps from when nobody can say what was withdrawn.
#[tokio::test]
async fn a_journal_that_is_switched_off_holds_up_nothing_and_leaves_a_gap() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    store.set_refusing(true).await.expect("the disk is full");
    svc.set_research_objection(ehr, true, None)
        .await
        .expect_err("refused while the journal cannot be written");
    ferroehr::withdrawals::restore::stop(&pool, true)
        .await
        .expect("stopped");
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("nothing waits for a journal");
    let notes: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.withdrawal")
        .fetch_one(&pool)
        .await
        .expect("a count");
    assert_eq!(notes, 0, "nobody would empty them");
    let standing = store.standing().await.expect("compares");
    assert!(
        matches!(
            standing,
            ferroehr::withdrawals::store::Standing::Stopped { since: Some(_) }
        ),
        "{standing}"
    );
}

/// Whoever has the files and a list of EHR ids learns of no erasure: its open name is
/// keyed. A restored store that takes the erasure up again gives it the same one.
#[tokio::test]
async fn an_erased_record_is_not_known_by_the_open_part_of_its_line() {
    const OTHER_KEY: &str = "//////////////////////////////////////////8=";
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    svc.admin_ehr_delete(ehr).await.expect("erased");
    store.copy().await.expect("copied");
    let held = journal(&place, "clinical");
    let lines = held.read(1).expect("the journal reads");
    let open = &lines.last().expect("a line").open;
    assert_eq!(
        open.id,
        held.name(ehr.0, open.at),
        "the same for a restored store"
    );
    let other = Journal::open(&place.0, "clinical", OTHER_KEY).expect("opens");
    assert_ne!(
        open.id,
        other.name(ehr.0, open.at),
        "and no one without the key"
    );
    assert_eq!(open.id.get_version_num(), 4, "it looks as every other name");
}
