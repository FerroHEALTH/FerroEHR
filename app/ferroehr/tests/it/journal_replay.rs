// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restored store and the journal that goes on after it (#8361): the store
//! holds what it held at the backup, the lines are those the lost server wrote
//! afterwards. No specification governs a restore: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::recovery::journal::JournalPlan;
use ferroehr::service::admin::recovery::{Reason, Standing};
use ferroehr::withdrawals::journal::{Act, Journal, Sealed, State};
use ferroehr::withdrawals::store::Store;
use jiff::Timestamp;
use sqlx::PgPool;
use uuid::Uuid;

use crate::admin_fixture::repository;
use crate::fixtures::create_ehr;
use crate::pmir_operator::operator;
use crate::policy_fixtures::{ADMIN, capability, granted, granting, scope};
use crate::withdrawals::{KEY, Place, head};

const OTHER_KEY: &str = "//////////////////////////////////////////8=";

fn journal(place: &Place, store: &'static str) -> Journal {
    Journal::open(&place.0, store, KEY).expect("the journal opens")
}

/// The store of `name` whose journal began in `place`.
async fn begun(pool: &PgPool, place: &Place, name: &'static str) -> Store {
    let store = Store::new(pool.clone(), Arc::new(journal(place, name)));
    store.begin().await.expect("the journal begins");
    store.copy().await.expect("copied");
    store
}

/// An act on `ehr` the lost server did `at`.
fn act(kind: &str, ehr: EhrId, state: Option<State>) -> Sealed {
    Sealed {
        kind: kind.to_owned(),
        ehr_id: Some(ehr.0),
        object_id: None,
        state,
    }
}

/// Writes `acts` after the newest line `store` knows, as the lost server did.
async fn lost(pool: &PgPool, journal: &Journal, acts: Vec<Sealed>) {
    let (mut number, mut previous) = head(pool).await;
    for sealed in acts {
        number += 1;
        let act = Act {
            id: Uuid::now_v7(),
            at: Timestamp::now(),
            sealed,
            replaces: BTreeSet::new(),
        };
        previous = journal
            .append(number.unsigned_abs(), &previous, &act)
            .expect("the line is written");
    }
}

fn standings(plan: &JournalPlan) -> Vec<Standing> {
    plan.stores
        .iter()
        .flat_map(|store| store.acts.iter().map(|line| line.standing))
        .collect()
}

async fn replayed(svc: &FerroEhrService, stores: &[Store]) -> JournalPlan {
    let plan = svc.journal_plan(stores).await.expect("the plan");
    let digest = plan.digest().expect("a digest");
    ferroehr::system_log::access_context::with_roles(
        vec![ADMIN.to_owned()],
        svc.apply_journal(&operator(), stores, &digest, false),
    )
    .await
    .expect("the plan is applied")
}

async fn settings(svc: &FerroEhrService, ehr: EhrId) -> serde_json::Value {
    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    versions.into_iter().next().expect("a version").1
}

fn access(settings: Option<serde_json::Value>) -> State {
    let mut body = serde_json::json!({ "_type": "EHR_ACCESS" });
    if let Some(settings) = settings {
        body["settings"] = settings;
    }
    State::Version {
        class: "EHR_ACCESS".to_owned(),
        lifecycle_state: "532".to_owned(),
        content: Some(body.to_string()),
    }
}

fn objection(at: Option<Timestamp>) -> State {
    State::ResearchObjection {
        objected_at: at,
        ground: None,
    }
}

/// GDPR Art. 17, 18 and 21, Regulation (EU) 2025/327 Art. 10: none ends with a
/// restore. The second run finds nothing to do and writes nothing.
#[tokio::test]
async fn what_was_withdrawn_after_the_backup_is_in_force_again_once() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let (erased, restricted) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let (objects, opts_out, closed) = (
        create_ehr(&svc).await,
        create_ehr(&svc).await,
        create_ehr(&svc).await,
    );
    let store = begun(&pool, &place, "clinical").await;
    let asked = Timestamp::now();
    let mut restriction = act(
        "restriction",
        restricted,
        Some(State::Restriction {
            object: None,
            ground: "gdpr-18-1-b".to_owned(),
            requested_at: asked,
            lifted_at: None,
        }),
    );
    restriction.object_id = Some(Uuid::now_v7());
    let flags = State::EhrFlags {
        is_queryable: false,
        is_modifiable: true,
    };
    let opted_out = access(Some(crate::admin_existence::restricted()));
    let acts = vec![
        act("ehr_erased", erased, None),
        restriction,
        act("research_objection", objects, Some(objection(Some(asked)))),
        act("access_settings", opts_out, Some(opted_out)),
        act("ehr_flags", closed, Some(flags)),
    ];
    lost(&pool, &journal(&place, "clinical"), acts).await;

    let stores = [store];
    let plan = svc.journal_plan(&stores).await.expect("the plan");
    assert_eq!(standings(&plan), [Standing::ToDo; 5]);
    let plan = replayed(&svc, &stores).await;
    assert_eq!(standings(&plan), [Standing::Done; 5]);

    let known = svc.admin_ehr_existence(&[erased]).await.expect("reads");
    assert!(!matches!(known.as_slice(), [(_, Existence::Exists)]));
    let register = svc.restriction_register(restricted).await.expect("reads");
    let grounds: Vec<&str> = register.iter().map(|row| row.ground.as_str()).collect();
    assert_eq!(grounds, ["gdpr-18-1-b"], "the ground stays");
    let objected = svc.research_objection(objects).await.expect("reads");
    assert!(objected.objected_at.is_some());
    assert_eq!(
        settings(&svc, opts_out).await,
        crate::admin_existence::restricted()
    );
    let queryable: bool = sqlx::query_scalar("SELECT is_queryable FROM ehr WHERE id = $1")
        .bind(closed.0)
        .fetch_one(&pool)
        .await
        .expect("the flag reads");
    assert!(!queryable);

    let before = head(&pool).await;
    let again = replayed(&svc, &stores).await;
    assert!(standings(&again).is_empty(), "nothing is owed");
    assert_eq!(head(&pool).await, before, "and nothing is written");
}

/// The newest line of an object wins, so what the person took back before the
/// loss stays taken back.
#[tokio::test]
async fn an_opt_out_that_was_withdrawn_before_the_loss_does_not_come_back() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    let current = versions.first().expect("a version").0.clone();
    svc.commit_ehr_access_settings(ehr, &current, crate::admin_existence::restricted())
        .await
        .expect("the backup holds the opt-out");
    let stores = [begun(&pool, &place, "clinical").await];
    let taken_back = act("access_settings", ehr, Some(access(None)));
    lost(&pool, &journal(&place, "clinical"), vec![taken_back]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    assert!(settings(&svc, ehr).await.is_null());
}

#[tokio::test]
async fn an_act_done_after_the_restore_stands() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let withdrew = act("research_objection", ehr, Some(objection(None)));
    lost(&pool, &journal(&place, "clinical"), vec![withdrew]).await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("the patient objects on the restored server");
    let plan = replayed(&svc, &stores).await;
    assert_eq!(standings(&plan), [Standing::AlreadyDone]);
    let objected = svc.research_objection(ehr).await.expect("reads");
    assert!(objected.objected_at.is_some());
}

#[tokio::test]
async fn an_ended_grant_ends_again() {
    let (_db, pool, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let grant = capability("data_origin", &[scope("origin", "pacs.example")]);
    let (_, role) = granted(&svc, "a-client", &[grant]).await;
    let role: VoId = crate::fixtures::object(&role);
    let shared = pool;
    let pool = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let stores = [begun(&pool, &place, "party").await];
    let ended = Sealed {
        kind: "party_deleted".to_owned(),
        ehr_id: None,
        object_id: Some(role.0),
        state: None,
    };
    lost(&pool, &journal(&place, "party"), vec![ended]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let state: String = sqlx::query_scalar(
        "SELECT v.lifecycle_state FROM party.vo_head h JOIN party.version v \
           ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version WHERE h.vo_id = $1",
    )
    .bind(role.0)
    .fetch_one(&pool)
    .await
    .expect("the role reads");
    assert_eq!(state, "523");
}

/// A change of the access policy is a person's to do, and the store owes it
/// until it is closed.
#[tokio::test]
async fn what_is_left_by_hand_is_owed_until_it_is_closed() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let stores = [begun(&pool, &place, "clinical").await];
    let mut policy = act("access_policy", EhrId(Uuid::nil()), None);
    policy.ehr_id = None;
    lost(&pool, &journal(&place, "clinical"), vec![policy]).await;
    let plan = replayed(&svc, &stores).await;
    assert_eq!((standings(&plan), plan.left()), (vec![Standing::ByHand], 1));
    let standing = stores[0].standing().await.expect("compares").to_string();
    assert!(standing.contains("recovery close --journal"), "{standing}");
    let ids = [plan.stores[0].acts[0].id];
    let none = [Uuid::now_v7()];
    svc.close_journal_acts(&operator(), &stores, &none, Reason::DoneAgain)
        .await
        .expect_err("an unknown id closes nothing");
    svc.close_journal_acts(&operator(), &stores, &ids, Reason::DoneAgain)
        .await
        .expect("closed");
    let standing = stores[0].standing().await.expect("compares");
    assert_eq!(standing, ferroehr::withdrawals::store::Standing::Even);
}

/// A backup from before the journal: what lies between them is accepted by
/// name or nothing is done.
#[tokio::test]
async fn a_gap_is_accepted_by_name() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [Store::new(
        pool.clone(),
        Arc::new(journal(&place, "clinical")),
    )];
    let erased = act("ehr_erased", ehr, None);
    lost(&pool, &journal(&place, "clinical"), vec![erased]).await;
    let plan = svc.journal_plan(&stores).await.expect("the plan");
    assert!(plan.has_gap());
    let digest = plan.digest().expect("a digest");
    let by = operator();
    let refused = svc.apply_journal(&by, &stores, &digest, false).await;
    let refused = refused.expect_err("refused").to_string();
    assert!(refused.contains("--accept-gap"), "{refused}");
    let plan = svc
        .apply_journal(&by, &stores, &digest, true)
        .await
        .expect("accepted");
    assert_eq!(standings(&plan), [Standing::Done]);
}

#[tokio::test]
async fn another_key_and_a_damaged_line_stop_the_replay() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    begun(&pool, &place, "clinical").await;
    let erased = act("ehr_erased", ehr, None);
    lost(&pool, &journal(&place, "clinical"), vec![erased]).await;
    let other = Journal::open(&place.0, "clinical", OTHER_KEY).expect("opens");
    let stores = [Store::new(pool.clone(), Arc::new(other))];
    let refused = svc.journal_plan(&stores).await.expect_err("refused");
    assert!(refused.to_string().contains("key_file"), "{refused}");
    let line = place.0.join("clinical").join(format!("{:020}.json", 2));
    let text = std::fs::read_to_string(&line).expect("the line reads");
    let changed = text.replace("\"replaces\":[]", "\"replaces\":[1]");
    std::fs::write(&line, changed).expect("the line is changed");
    let stores = [Store::new(
        pool.clone(),
        Arc::new(journal(&place, "clinical")),
    )];
    let refused = svc.journal_plan(&stores).await.expect_err("refused");
    assert!(refused.to_string().contains("accept-gap"), "{refused}");
}

/// The journal is gone and the database is not: every act the store holds is
/// written again, after the line the store names.
#[tokio::test]
async fn a_lost_journal_begins_anew_with_what_the_store_holds() {
    let (_db, pool, svc) = repository().await;
    let (place, empty) = (Place::new(), Place::new());
    let ehr = create_ehr(&svc).await;
    begun(&pool, &place, "clinical").await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    let store = Store::new(pool.clone(), Arc::new(journal(&empty, "clinical")));
    let lines = svc
        .begin_journal_anew(&operator(), &store)
        .await
        .expect("begun");
    assert!(lines >= 2, "the objection and the beginning, not {lines}");
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, ferroehr::withdrawals::store::Standing::Even);
    svc.begin_journal_anew(&operator(), &store)
        .await
        .expect_err("a journal that stands even is never begun anew");
}

/// Older lines go when no backup needs them, and the newest one stays.
#[tokio::test]
async fn old_lines_go_and_the_newest_stays() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    store.copy().await.expect("copied");
    let newest = head(&pool).await.0.unsigned_abs();
    store.forget(Timestamp::MAX).await.expect("forgotten");
    let left = journal(&place, "clinical").numbers().expect("reads");
    assert_eq!(left, BTreeSet::from([newest]));
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, ferroehr::withdrawals::store::Standing::Even);
}
