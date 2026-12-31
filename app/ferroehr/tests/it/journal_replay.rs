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
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::withdrawals::access::{EhrAccess, POLICY, PartyContent, Restriction, Sealed, State};
use ferroehr::withdrawals::journal::{Act, Journal};
use ferroehr::withdrawals::store::Store;
use jiff::Timestamp;
use sqlx::PgPool;
use uuid::Uuid;

use crate::admin_fixture::repository;
use crate::fixtures::{composition, create_ehr, if_match, uv};
use crate::pmir_operator::operator;
use crate::policy_fixtures::{ADMIN, as_admin, capability, create, granted, granting, role, scope};
use crate::withdrawals::{KEY, Place, head};

const OTHER_KEY: &str = "//////////////////////////////////////////8=";

pub(crate) fn journal(place: &Place, store: &'static str) -> Journal {
    Journal::open(&place.0, store, KEY).expect("the journal opens")
}

/// The store of `name` with the journal in `place`, as it is.
pub(crate) fn opened(pool: &PgPool, place: &Place, name: &'static str) -> Store {
    Store::new(pool.clone(), Arc::new(journal(place, name)), Arc::default())
}

/// The store of `name` whose journal began in `place`.
pub(crate) async fn begun(pool: &PgPool, place: &Place, name: &'static str) -> Store {
    let store = opened(pool, place, name);
    store.begin().await.expect("a start");
    let standing = store.standing().await.expect("compares");
    if standing == ferroehr::withdrawals::store::Standing::NotBegun {
        store.begin_anew().await.expect("the journal begins");
    }
    store.copy().await.expect("copied");
    store
}

/// The line about `ehr` after the lost server did `change`.
pub(crate) async fn after(
    store: &Store,
    ehr: EhrId,
    change: impl FnOnce(&mut EhrAccess),
) -> Sealed {
    let mut state = store.now(ehr.0).await.expect("it reads");
    let State::Ehr(access) = &mut state else {
        panic!("the EHR is there");
    };
    access.subject = None;
    change(access);
    let object = ehr.0;
    Sealed { object, state }
}

/// The line about an `object` that was erased: a party, or an EHR in a journal of
/// v6.0.0-rc21, which does not say what had moved on from it.
pub(crate) fn gone(object: Uuid) -> Sealed {
    let state = State::Erased;
    Sealed { object, state }
}

/// Writes `acts` after the newest line the store behind `pool` knows, as the lost server
/// did, whose clock was wrong: no order hangs on an instant.
pub(crate) async fn lost(pool: &PgPool, journal: &Journal, acts: Vec<Sealed>) {
    let (mut number, mut previous) = head(pool).await;
    for sealed in acts {
        number += 1;
        let act = Act {
            id: Uuid::now_v7(),
            at: Timestamp::UNIX_EPOCH,
            sealed,
            replaces: None,
        };
        previous = journal
            .append(number.unsigned_abs(), &previous, &act)
            .expect("the line is written");
    }
}

pub(crate) fn standings(plan: &JournalPlan) -> Vec<Standing> {
    plan.stores
        .iter()
        .flat_map(|store| store.acts.iter().map(|line| line.standing))
        .collect()
}

pub(crate) async fn replayed(svc: &FerroEhrService, stores: &[Store]) -> JournalPlan {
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

fn asked(object: Option<Uuid>, ground: &str) -> Restriction {
    Restriction {
        id: Uuid::now_v7(),
        object,
        ground: ground.to_owned(),
        requested_at: Timestamp::now(),
        lifted_at: None,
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
    let settings_text = crate::admin_existence::restricted().to_string();
    let acts = vec![
        gone(erased.0),
        after(&store, restricted, |ehr| {
            ehr.restrictions.push(asked(None, "gdpr-18-1-b"));
        })
        .await,
        after(&store, objects, |ehr| ehr.objects = true).await,
        after(&store, opts_out, |ehr| ehr.settings = Some(settings_text)).await,
        after(&store, closed, |ehr| ehr.is_queryable = false).await,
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
    let taken_back = after(&stores[0], ehr, |ehr| ehr.settings = None).await;
    lost(&pool, &journal(&place, "clinical"), vec![taken_back]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    assert!(settings(&svc, ehr).await.is_null());
}

/// The store cannot tell it from one the backup caught before it was copied, so a person
/// says which of the two holds.
#[tokio::test]
async fn an_act_done_after_the_restore_stands_until_a_person_decides() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let withdrew = after(&stores[0], ehr, |ehr| ehr.is_queryable = false).await;
    lost(&pool, &journal(&place, "clinical"), vec![withdrew]).await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("the patient objects on the restored server");
    for run in ["first", "second", "third"] {
        let plan = replayed(&svc, &stores).await;
        assert_eq!(standings(&plan), [Standing::ByHand], "the {run} run");
        let objected = svc.research_objection(ehr).await.expect("reads");
        assert!(objected.objected_at.is_some(), "after the {run} run");
    }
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
    let mut state = stores[0].now(role.0).await.expect("it reads");
    let State::Party(access) = &mut state else {
        panic!("the role is there");
    };
    "523".clone_into(&mut access.lifecycle_state);
    access.content = None;
    let object = role.0;
    let ended = Sealed { object, state };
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
    let (object, state) = (POLICY, State::Policy);
    let policy = Sealed { object, state };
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
    let stores = [opened(&pool, &place, "clinical")];
    let erased = gone(ehr.0);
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
    let erased = gone(ehr.0);
    lost(&pool, &journal(&place, "clinical"), vec![erased]).await;
    let other = Journal::open(&place.0, "clinical", OTHER_KEY).expect("opens");
    let stores = [Store::new(pool.clone(), Arc::new(other), Arc::default())];
    let refused = svc.journal_plan(&stores).await.expect_err("refused");
    assert!(refused.to_string().contains("key_file"), "{refused}");
    let line = place.0.join("clinical").join(format!("{:020}.json", 2));
    let text = std::fs::read_to_string(&line).expect("the line reads");
    let changed = text.replace("\"replaces\":null", "\"replaces\":1");
    std::fs::write(&line, changed).expect("the line is changed");
    let stores = [opened(&pool, &place, "clinical")];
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
    let store = opened(&pool, &empty, "clinical");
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

/// Older lines go when no backup needs them. The newest one stays, so an empty line
/// takes that place and the last act goes with the others, once.
#[tokio::test]
async fn old_lines_go_and_an_empty_one_stays() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let store = begun(&pool, &place, "clinical").await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    store.copy().await.expect("copied");
    let last = head(&pool).await.0.unsigned_abs();
    for _ in 0..2 {
        store.forget(Timestamp::MAX).await.expect("forgotten");
        let left = journal(&place, "clinical").numbers().expect("reads");
        assert_eq!(left, BTreeSet::from([last + 1]));
    }
    let lines = journal(&place, "clinical")
        .read(last + 1)
        .expect("it reads");
    let kind = lines[0].sealed.as_ref().map(|sealed| sealed.state.name());
    assert_eq!(kind, Some("empty"));
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, ferroehr::withdrawals::store::Standing::Even);
}

/// The register of restrictions of `ehr`: each ground and whether it is lifted.
async fn register(svc: &FerroEhrService, ehr: EhrId) -> Vec<(String, bool)> {
    let rows = svc.restriction_register(ehr).await.expect("reads");
    let mut register: Vec<(String, bool)> = rows
        .into_iter()
        .map(|row| (row.ground, row.lifted_at.is_some()))
        .collect();
    register.sort();
    register
}

/// An EHR under a restriction takes no new `EHR_STATUS`, so the flags are written first; the
/// restriction is in force also where something beside it cannot be written (#8824).
#[tokio::test]
async fn an_ehr_that_changed_before_it_was_restricted_comes_back_whole() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let (whole, broken) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let stores = [begun(&pool, &place, "clinical").await];
    let closed = |ehr: &mut EhrAccess| {
        ehr.is_modifiable = false;
        ehr.restrictions.push(asked(None, "gdpr-18-1-c"));
    };
    let unreadable = |ehr: &mut EhrAccess| {
        ehr.settings = Some("no settings".to_owned());
        ehr.restrictions.push(asked(None, "gdpr-18-1-c"));
    };
    let acts = vec![
        after(&stores[0], whole, closed).await,
        after(&stores[0], broken, unreadable).await,
    ];
    stores[0].copy().await.expect("the backup knows both");
    lost(&pool, &journal(&place, "clinical"), acts).await;
    assert_eq!(
        standings(&replayed(&svc, &stores).await),
        [Standing::Done, Standing::Failed]
    );
    let in_force = ("gdpr-18-1-c".to_owned(), false);
    for ehr in [whole, broken] {
        assert_eq!(register(&svc, ehr).await, std::slice::from_ref(&in_force));
    }
    let open: bool = sqlx::query_scalar("SELECT is_modifiable FROM ehr WHERE id = $1")
        .bind(whole.0)
        .fetch_one(&pool)
        .await
        .expect("the flag reads");
    assert!(!open, "the EHR is closed again");
}

/// The replay of v6.0.0-rc20 and rc21 put the restriction in force and could not write the
/// flags then; this one writes them past it (#8824).
#[tokio::test]
async fn a_replay_goes_on_where_the_restriction_was_put_in_force_first() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let act = after(&stores[0], ehr, |ehr| {
        ehr.is_modifiable = false;
        ehr.restrictions.push(asked(None, "gdpr-18-1-c"));
    })
    .await;
    let State::Ehr(line) = &act.state else {
        panic!("the EHR is there");
    };
    let one = line.restrictions[0].id;
    stores[0].copy().await.expect("the backup knows it");
    lost(&pool, &journal(&place, "clinical"), vec![act]).await;
    svc.restrict_processing(ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("restricted");
    for sql in [
        "UPDATE restriction SET id = $1 WHERE ehr_id = $2",
        // The notes of a replay are of its own acts, which v6.0.0-rc21 left owed.
        "DELETE FROM withdrawal_note WHERE $1 IS NOT NULL AND object_id = $2",
    ] {
        sqlx::query(sql)
            .bind(one)
            .bind(ehr.0)
            .execute(&pool)
            .await
            .expect("as that replay left it");
    }
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let open: bool = sqlx::query_scalar("SELECT is_modifiable FROM ehr WHERE id = $1")
        .bind(ehr.0)
        .fetch_one(&pool)
        .await
        .expect("the flag reads");
    assert!(!open, "the EHR is closed again");
    let in_force = ("gdpr-18-1-c".to_owned(), false);
    assert_eq!(register(&svc, ehr).await, [in_force], "none was lifted");
}

/// GDPR Art. 18(3): the lift is of the one request it was about. A request made
/// since the restore stays in force.
#[tokio::test]
async fn a_lift_is_done_again_and_a_newer_restriction_stands() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let (lifted, again) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let stores = [begun(&pool, &place, "clinical").await];
    let mut acts = Vec::new();
    for ehr in [lifted, again] {
        svc.restrict_processing(ehr, None, "gdpr-18-1-a", None)
            .await
            .expect("the backup holds the restriction");
        let lift = |ehr: &mut EhrAccess| ehr.restrictions[0].lifted_at = Some(Timestamp::now());
        acts.push(after(&stores[0], ehr, lift).await);
    }
    stores[0].copy().await.expect("the backup knows both");
    lost(&pool, &journal(&place, "clinical"), acts).await;
    assert_eq!(
        standings(&replayed(&svc, &stores).await),
        [Standing::Done; 2]
    );
    svc.restrict_processing(again, None, "gdpr-18-1-b", None)
        .await
        .expect("the patient asks once more on the restored server");
    let first = ("gdpr-18-1-a".to_owned(), true);
    assert_eq!(register(&svc, lifted).await, std::slice::from_ref(&first));
    let newer = ("gdpr-18-1-b".to_owned(), false);
    assert_eq!(register(&svc, again).await, [first, newer]);
    let marked: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM ehr WHERE restricted_at IS NOT NULL")
            .fetch_all(&pool)
            .await
            .expect("the marks read");
    assert_eq!(marked, [again.0]);
}

#[tokio::test]
async fn one_restricted_document_is_restricted_again_and_no_other() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let mut documents = Vec::new();
    for name in ["one", "other"] {
        let written = svc
            .create_composition(ehr, uv(&composition(name), "249", None))
            .await
            .expect("the backup holds the document");
        documents.push(written.vo_id.0);
    }
    let stores = [begun(&pool, &place, "clinical").await];
    let asked = after(&stores[0], ehr, |ehr| {
        ehr.restrictions
            .push(asked(Some(documents[0]), "gdpr-18-1-a"));
    })
    .await;
    lost(&pool, &journal(&place, "clinical"), vec![asked]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let restricted: Vec<Uuid> =
        sqlx::query_scalar("SELECT vo_id FROM vo_head WHERE restricted_at IS NOT NULL")
            .fetch_all(&pool)
            .await
            .expect("the marks read");
    assert_eq!(restricted, documents[..1]);
}

/// RM ehr master04 §EHR Status: `is_modifiable` closes the contents of the EHR.
/// The access settings are none of them, so a later opt-out is done as well.
#[tokio::test]
async fn an_ehr_that_was_closed_is_closed_again_and_takes_its_opt_out() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = create_ehr(&svc).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let settings_text = crate::admin_existence::restricted().to_string();
    let closed = after(&stores[0], ehr, |ehr| {
        ehr.is_modifiable = false;
        ehr.settings = Some(settings_text);
    })
    .await;
    lost(&pool, &journal(&place, "clinical"), vec![closed]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    svc.create_composition(ehr, uv(&composition("late"), "249", None))
        .await
        .expect_err("a closed EHR takes no document");
    let held = settings(&svc, ehr).await;
    assert_eq!(held, crate::admin_existence::restricted());
}

/// The act of the newest line in `place`.
pub(crate) fn newest(place: &Place, store: &'static str) -> Sealed {
    let lines = journal(place, store).read(1).expect("the journal reads");
    let line = lines.into_iter().next_back().expect("a line");
    line.sealed.expect("the newest line has its content")
}

/// The content of the version `sealed` holds.
fn body(sealed: &Sealed) -> serde_json::Value {
    let State::Party(party) = &sealed.state else {
        panic!("no party");
    };
    match &party.content {
        Some(PartyContent::Other(text)) => serde_json::from_str(text).expect("canonical JSON"),
        Some(PartyContent::Person(person)) => serde_json::to_value(person).expect("JSON"),
        None => panic!("no content"),
    }
}

/// A change that took a capability from a role ends that access again. The line
/// is one the server wrote.
#[tokio::test]
async fn a_changed_role_is_changed_again() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let (kept, ended) = (
        capability("data_origin", &[scope("origin", "pacs.example")]),
        capability("data_origin", &[scope("origin", "lab.example")]),
    );
    let both = [kept.clone(), ended];
    let (agent, uid) = granted(&svc, "a-client", &both).await;
    let pool = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let stores = [begun(&pool, &place, "party").await];
    let narrowed = changed(&svc, (PartyKind::Role, &uid), &role(agent, &[kept]), "532").await;
    stores[0].copy().await.expect("copied");
    let line = newest(&place, "party");
    changed(
        &svc,
        (PartyKind::Role, &narrowed),
        &role(agent, &both),
        "532",
    )
    .await;
    stores[0].copy().await.expect("the backup holds both");

    lost(&pool, &journal(&place, "party"), vec![line.clone()]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let held = body(&newest(&place, "party"));
    assert_eq!(held["capabilities"], body(&line)["capabilities"]);
    let held = held.to_string();
    assert!(
        held.contains("pacs.example") && !held.contains("lab.example"),
        "the role holds what the change left"
    );
}

/// Commits `body` over the version `uid` of a party in the lifecycle state
/// `state`, and returns the uid it got.
pub(crate) async fn changed(
    svc: &FerroEhrService,
    (kind, uid): (PartyKind, &str),
    body: &serde_json::Value,
    state: &str,
) -> String {
    let mut write = WriteRequest::new(crate::typed_body::typed(body));
    write.lifecycle_state = Some(state.to_owned());
    write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    let party = crate::fixtures::object(uid);
    let written =
        as_admin(async { Box::pin(svc.party_update(kind, party, if_match(uid), write)).await })
            .await
            .expect("the party changes");
    written.meta.expect("a version").uid
}

/// RM common master06 §Version Lifecycle: a person who left is inactive again.
/// Their name is not in the journal, so what the backup says of them stays.
#[tokio::test]
async fn a_person_who_was_set_inactive_is_inactive_again() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let doctor = crate::access_eval_examples::person("Dr Nobody", &[]);
    let (person, uid) = create(&svc, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    let pool = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let stores = [begun(&pool, &place, "party").await];
    let left = changed(&svc, (PartyKind::Person, &uid), &doctor, "800").await;
    stores[0].copy().await.expect("copied");
    let line = newest(&place, "party");
    assert!(
        !body(&line).to_string().contains("Dr Nobody"),
        "no name is in the journal"
    );
    changed(&svc, (PartyKind::Person, &left), &doctor, "532").await;
    stores[0].copy().await.expect("the backup has them active");

    lost(&pool, &journal(&place, "party"), vec![line]).await;
    assert_eq!(standings(&replayed(&svc, &stores).await), [Standing::Done]);
    let (state, body): (String, String) = sqlx::query_as(
        "SELECT v.lifecycle_state, v.body::text FROM party.vo_head h JOIN party.version v \
           ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version WHERE h.vo_id = $1",
    )
    .bind(person.0)
    .fetch_one(&pool)
    .await
    .expect("the person reads");
    assert_eq!(state, "800");
    assert!(
        body.contains("Dr Nobody"),
        "the name is as the backup has it"
    );
}

/// The machine stops after the first act was done and before the store noted
/// it. The server does not serve, and the second run ends what the first began.
#[tokio::test]
async fn a_replay_that_was_cut_off_goes_on_where_it_stopped() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let (erased, objects) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let stores = [begun(&pool, &place, "clinical").await];
    let acts = vec![
        gone(erased.0),
        after(&stores[0], objects, |ehr| ehr.objects = true).await,
    ];
    lost(&pool, &journal(&place, "clinical"), acts).await;
    let pending = stores[0].pending().await.expect("reads");
    stores[0].take_over(&pending).await.expect("taken over");
    svc.admin_ehr_delete(erased).await.expect("the first act");

    let owed = ferroehr::withdrawals::store::Standing::Owed { acts: 2 };
    assert_eq!(stores[0].standing().await.expect("compares"), owed);
    let plan = replayed(&svc, &stores).await;
    assert_eq!(standings(&plan), [Standing::NotInStore, Standing::Done]);
    let objected = svc.research_objection(objects).await.expect("reads");
    assert!(objected.objected_at.is_some());
    let even = ferroehr::withdrawals::store::Standing::Even;
    assert_eq!(stores[0].standing().await.expect("compares"), even);
}

/// The journal was lost and begun anew, and then the database is lost too: the
/// backup of before is older than the first line, and what the new journal
/// holds is done again.
#[tokio::test]
async fn a_backup_from_before_the_new_journal_is_replayed_from_it() {
    let (_db, pool, svc) = repository().await;
    let (place, anew) = (Place::new(), Place::new());
    let ehr = create_ehr(&svc).await;
    begun(&pool, &place, "clinical").await;
    let backup = head(&pool).await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    let store = opened(&pool, &anew, "clinical");
    store.begin_anew().await.expect("begun anew");
    crate::withdrawals::restore(&pool, backup).await;
    sqlx::query("UPDATE ehr SET research_objected_at = NULL WHERE id = $1")
        .bind(ehr.0)
        .execute(&pool)
        .await
        .expect("the backup holds no objection");
    sqlx::query("DELETE FROM withdrawal_note")
        .execute(&pool)
        .await
        .expect("and no note of one");

    let stores = [store];
    let plan = svc.journal_plan(&stores).await.expect("the plan");
    assert_eq!(standings(&plan), [Standing::ToDo]);
    let digest = plan.digest().expect("a digest");
    let by = operator();
    let applied = svc
        .apply_journal(&by, &stores, &digest, plan.has_gap())
        .await
        .expect("applied");
    assert_eq!(standings(&applied), [Standing::Done]);
    let objected = svc.research_objection(ehr).await.expect("reads");
    assert!(objected.objected_at.is_some());
}

/// A full disk keeps no stolen account open.
#[tokio::test]
async fn an_access_ends_while_the_journal_cannot_be_written() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let grant = capability("data_origin", &[scope("origin", "pacs.example")]);
    let (_, uid) = granted(&svc, "a-client", &[grant]).await;
    let pool = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let store = begun(&pool, &place, "party").await;
    store.set_refusing(true).await.expect("noted");
    crate::policy_fixtures::delete(&svc, PartyKind::Role, &uid).await;
    store.copy().await.expect("copied when it can be");
    let State::Party(ended) = newest(&place, "party").state else {
        panic!("the role is named");
    };
    assert_eq!(ended.lifecycle_state, "523");
}

/// What the server logs, as an operator reads it.
#[derive(Clone, Default)]
struct Logged(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Logged {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// GDPR Art. 5(1)(f): the log is read by more people than the journal's key.
/// The store refuses one of the acts, whose error names the row.
#[tokio::test]
async fn no_log_line_of_a_replay_names_a_record_a_person_or_a_ground() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let (erased, refused) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let doctor = crate::access_eval_examples::person("Dr Nobody", &[]);
    let (person, _) = create(&svc, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    let party = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let stores = [
        begun(&shared, &place, "clinical").await,
        begun(&party, &place, "party").await,
    ];
    let unknown = after(&stores[0], refused, |ehr| {
        ehr.restrictions.push(asked(None, "no-such-ground"));
    })
    .await;
    let acts = vec![gone(erased.0), unknown];
    lost(&shared, &journal(&place, "clinical"), acts).await;
    let mut state = stores[1].now(person.0).await.expect("it reads");
    if let State::Party(left) = &mut state {
        "800".clone_into(&mut left.lifecycle_state);
    }
    let object = person.0;
    lost(
        &party,
        &journal(&place, "party"),
        vec![Sealed { object, state }],
    )
    .await;

    let logged = Logged::default();
    let writer = logged.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let watching = tracing::subscriber::set_default(subscriber);
    let plan = replayed(&svc, &stores).await;
    drop(watching);

    let done = [Standing::Done, Standing::Failed, Standing::Done];
    assert_eq!(standings(&plan), done);
    let logged = logged.0.lock().expect("the log").clone();
    let logged = String::from_utf8(logged).expect("text");
    assert!(logged.contains("an act was not done again"), "{logged}");
    for hidden in [
        erased.to_string(),
        refused.to_string(),
        person.to_string(),
        "Dr Nobody".to_owned(),
        "no-such-ground".to_owned(),
    ] {
        let told = logged.lines().find(|line| line.contains(&hidden));
        assert_eq!(told, None, "a log line names it");
    }
}
