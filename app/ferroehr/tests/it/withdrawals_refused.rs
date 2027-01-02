// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What is refused while the journal of withdrawals takes no act and what is done all the
//! same, held to the list in the book, and what an operator does for a person in danger.
//! No openEHR spec governs it: our own design (#8361).

use std::collections::BTreeSet;

use ferroehr::db::domain::DomainPools;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::storage::error::StorageError;
use ferroehr::withdrawals::store::Standing;
use sqlx::PgPool;
use uuid::Uuid;

use crate::access_eval_examples::person;
use crate::admin_fixture::repository;
use crate::journal_replay::{begun, changed, opened};
use crate::policy_fixtures::{create, granting};
use crate::withdrawals::{Place, deleted, erase};

const PAGE: &str = include_str!("../../../../website/book/src/database-operations.md");

/// Each act on the EHR `$1`: the trigger that notes it, what the page calls it, the
/// statement, and whether it is refused.
const ACTS: &[(&str, &str, &str, bool)] = &[
    (
        "restriction_withdrawn",
        "a restriction of processing",
        "INSERT INTO clinical.restriction (ehr_id, ground) VALUES ($1, 'gdpr-18-1-a')",
        true,
    ),
    (
        "restriction_withdrawn",
        "the lift of a restriction",
        "UPDATE clinical.restriction SET lifted_at = now() WHERE ehr_id = $1",
        false,
    ),
    (
        "access_delay_placed",
        "a hold a professional places on a result",
        "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until) \
         VALUES ($1, gen_random_uuid(), 'professional', now() + interval '1 day')",
        true,
    ),
    (
        "access_delay_released",
        "the release of a hold on a result",
        "UPDATE clinical.access_delay SET released_at = now() WHERE ehr_id = $1",
        false,
    ),
    (
        "access_delay_placed",
        "a hold that comes with its document by category",
        "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until) \
         VALUES ($1, gen_random_uuid(), 'category', now() + interval '1 day')",
        false,
    ),
    (
        "ehr_objection_withdrawn",
        "an objection to research",
        "UPDATE clinical.ehr SET research_objected_at = now() WHERE id = $1",
        true,
    ),
    (
        "ehr_objection_withdrawn",
        "the end of an objection",
        "UPDATE clinical.ehr SET research_objected_at = NULL WHERE id = $1",
        true,
    ),
    (
        "ehr_status_withdrawn",
        "`is_queryable`",
        "UPDATE clinical.ehr SET is_queryable = NOT is_queryable WHERE id = $1",
        true,
    ),
    (
        "ehr_status_withdrawn",
        "`is_modifiable`",
        "UPDATE clinical.ehr SET is_modifiable = NOT is_modifiable WHERE id = $1",
        true,
    ),
    (
        "ehr_status_withdrawn",
        "the subject",
        "UPDATE clinical.ehr SET subject_id = 'somebody', subject_namespace = 'else' \
          WHERE id = $1",
        true,
    ),
    (
        "tg_access_settings_notify",
        "the access settings of an EHR",
        "UPDATE clinical.access_settings SET sys_version = sys_version + 1 WHERE ehr_id = $1",
        true,
    ),
    (
        "policy_register_withdrawn",
        "a policy register",
        "INSERT INTO clinical.policy_register (register, version, document, committer) \
         SELECT 'audit-categories', 900, '{}', ($1::uuid)::text",
        true,
    ),
    (
        "access_policy_version_withdrawn",
        "the access policy",
        "INSERT INTO clinical.access_policy_version (version, vo_id, system_id, contribution_id, \
            commit_audit, time_committed, lifecycle_state, data) \
         VALUES (900, $1, 'test.system', gen_random_uuid(), '{}', now(), '532', '{}')",
        true,
    ),
    (
        "document_moved",
        "a move of a document out of an EHR",
        "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, reason, \
            decided_by, to_ehr_id, moved_from) \
         VALUES (gen_random_uuid(), $1, gen_random_uuid(), 'move', 'a reason', 'an operator', \
            gen_random_uuid(), 'a version')",
        true,
    ),
];

/// The page's two lists, on one line each: what is refused, and what is done.
fn lists() -> [String; 2] {
    let told = |from: &str, to: &str| {
        let (_, after) = PAGE.split_once(from).expect("the page has the list");
        let (list, _) = after.split_once(to).expect("the list ends");
        list.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (refused, done) = ("**Refused with `503`", "**Done as always");
    [told(refused, done), told(done, "**What tells you")]
}

async fn run(pool: &PgPool, act: &'static str, ehr: Uuid) -> Result<(), sqlx::Error> {
    let ran = sqlx::query(act).bind(ehr).execute(pool).await?;
    assert_eq!(ran.rows_affected(), 1, "{act}");
    Ok(())
}

/// Whether the store refused an act because its journal takes none.
fn refuses(error: &sqlx::Error) -> bool {
    let code = error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code);
    code.as_deref() == Some("FE361")
}

#[tokio::test]
async fn what_the_page_says_is_refused_is_refused_and_nothing_else() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let settings = crate::admin_existence::restricted();
    crate::outbox_access::commit_settings(&svc, ehr, settings).await;
    let store = begun(&pool, &place, "clinical").await;
    let [refused, done] = lists();

    // Every trigger that can refuse has its acts in the table, in either store.
    let raising: Vec<String> = sqlx::query_scalar(
        "SELECT t.tgname::text FROM pg_trigger t JOIN pg_proc p ON p.oid = t.tgfoid \
          WHERE p.prosrc LIKE '%FE361%' AND NOT t.tgisinternal AND t.tgparentid = 0",
    )
    .fetch_all(&pool)
    .await
    .expect("the catalogue reads");
    let raising: BTreeSet<&str> = raising.iter().map(String::as_str).collect();
    assert_eq!(raising, ACTS.iter().map(|(trigger, ..)| *trigger).collect());

    for (_, called, act, is_refused) in ACTS {
        store.set_refusing(true).await.expect("noted");
        let ran = run(&pool, act, ehr.0).await;
        if *is_refused {
            let error = ran.expect_err(called);
            assert!(refuses(&error), "{called}: {error}");
            assert!(refused.contains(called), "the page: {called}");
            store.set_refusing(false).await.expect("noted");
            run(&pool, act, ehr.0).await.expect(called);
        } else {
            ran.expect(called);
            assert!(done.contains(called), "the page: {called}");
        }
    }
    store.set_refusing(true).await.expect("noted");
    let error = deleted(&pool, ehr).await.expect_err("refused");
    assert!(matches!(error, StorageError::JournalRefuses), "{error}");
    assert!(refused.contains("the erasure of an EHR"), "the page");
}

/// The first step of the page for a person in danger, and what else is done to a party.
#[tokio::test]
async fn an_access_is_ended_while_no_journal_takes_it() {
    let (_db, shared, svc) = repository().await;
    let svc = granting(svc).await;
    let place = Place::new();
    let party = DomainPools::from_shared(&shared).party;
    let [clinical, store] = [
        begun(&shared, &place, "clinical").await,
        begun(&party, &place, "party").await,
    ];
    let doctor = person("Dr Nobody", &[]);
    let (holder, uid) = create(&svc, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    for store in [&clinical, &store] {
        store.set_refusing(true).await.expect("noted");
    }
    changed(&svc, (PartyKind::Person, &uid), &doctor, "800").await;
    assert_eq!(store.behind().await.expect("it answers").acts, 1);
    svc.physical_party_delete(holder).await.expect("erased");
    assert_eq!(store.behind().await.expect("it answers").acts, 1);
    let [_, done] = lists();
    for called in ["the end of a person's access", "the erasure of a party"] {
        assert!(done.contains(called), "the page: {called}");
    }
}

/// The second step: every server gets a new, empty directory, somebody accepts the gap,
/// and the restriction that was refused is taken. What waited has its line there.
#[tokio::test]
async fn a_new_directory_takes_the_restriction_that_was_refused() {
    let (_db, pool, svc) = repository().await;
    let (gone, new) = (Place::new(), Place::new());
    let ehr = crate::fixtures::create_ehr(&svc).await.0;
    let restrict = "INSERT INTO clinical.restriction (ehr_id, ground) VALUES ($1, 'gdpr-18-1-a')";
    let old = begun(&pool, &gone, "clinical").await;
    let erased = erase(&pool).await.expect("in force before the volume went");
    old.set_refusing(true).await.expect("noted");
    let error = run(&pool, restrict, ehr).await.expect_err("refused");
    assert!(refuses(&error), "{error}");

    let store = opened(&pool, &new, "clinical");
    store.begin_anew().await.expect("the gap is accepted");
    assert_eq!(store.standing().await.expect("compares"), Standing::Even);
    run(&pool, restrict, ehr).await.expect("in force");
    store.copy().await.expect("copied");
    let journal = crate::journal_replay::journal(&new, "clinical");
    let numbers = journal.numbers().expect("the directory reads");
    let first = numbers.first().expect("the journal begins");
    let held: BTreeSet<_> = journal
        .read(*first)
        .expect("the journal reads")
        .into_iter()
        .filter_map(|line| line.sealed)
        .map(|sealed| sealed.object)
        .collect();
    assert!(held.is_superset(&[erased, ehr].into()), "{held:?}");

    // A server that still has the old directory stops when that volume is back.
    let apart = old.standing().await.expect("compares");
    assert!(
        matches!(apart, Standing::JournalBehind { .. }),
        "every server gets the new directory: {apart}"
    );
}
