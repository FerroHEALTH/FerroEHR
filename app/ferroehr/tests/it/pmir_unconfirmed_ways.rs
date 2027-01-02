// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a merge nobody confirmed holds against what is no plain commit (#8869): a fill of the
//! sign-ins, a merge at the same moment, and the store of an earlier candidate. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling of a merge to its capabilities: our own design.

use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

use crate::outbox_feed::statements_like;
use crate::patient_index::NATIONAL;
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_refusals::{apply, receive};
use crate::pmir_signed_in::{LOGIN, carries, person, worked_in};
use crate::pmir_unconfirmed::{
    Joined, confirm, relative, represents, rewritten, signs_in, standing,
};
use crate::pmir_waiting::{Held, Pair, of, waiting};
use crate::policy_fixtures::{ADMIN, as_admin};
use ferroehr::db::acquire::acquire;
use ferroehr::party_binding::BindingMapping;
use ferroehr::party_binding::fill::{FillError, Lease, refill};
use ferroehr::party_binding::key_space::{KeySpace, KeySpaceState};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::confirmed::Which;

/// The issuer whose sign-ins were in use before [`LOGIN`]'s are.
const FIRST: &str = "https://first.example";

/// The shipped mapping, with the sign-ins of `issuers` in use.
fn mapping(issuers: &[&str]) -> BindingMapping {
    let issuers: Vec<String> = issuers.iter().map(|one| (*one).to_owned()).collect();
    let config = ferroehr::config::FerroEhrConfig::default();
    config
        .authz
        .party_binding
        .sections()
        .binding_mapping(&issuers, ADMIN)
        .expect("the mapping compiles")
}

async fn lease(svc: &FerroEhrService) -> Lease {
    svc.take_binding_lease(Uuid::now_v7())
        .await
        .expect("the replica boots")
        .expect("a lease")
}

/// The state of the sign-ins of [`LOGIN`].
async fn in_use(svc: &FerroEhrService) -> Option<KeySpaceState> {
    let spaces: Vec<KeySpace> = svc.binding_key_spaces().await.expect("the key spaces");
    spaces
        .into_iter()
        .find(|space| space.issuer == LOGIN)
        .map(|space| space.state)
}

/// The sign-ins of the portal are loaded before the portal is switched on: none of them is a
/// sign-in yet, so the merge is made without asking anybody. The pair, the merge, and the
/// server that switches the portal on.
async fn loaded_before(db: &testkit::TestDb) -> (Pair, Uuid, FerroEhrService) {
    let old = consumer(db).await.with_binding_mapping(mapping(&[FIRST]));
    let first = lease(&old).await;
    let pair = Pair::known(db, &old, (Held::SignIn, Held::Nothing)).await;
    worked_in(&old, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    pair.assert_merged(db, &old).await;
    let merge = standing(db).await[0];
    first.release().await.expect("released");
    let new = crate::pmir_person::reopened(db)
        .await
        .with_binding_mapping(mapping(&[FIRST, LOGIN]));
    (pair, merge, new)
}

/// [`loaded_before`], looked at once and refused, and then a new version of the joined
/// `PERSON`, whose commit writes the row of its sign-in: the portal is not on for that.
async fn written_since(db: &testkit::TestDb) -> (Uuid, FerroEhrService) {
    let (pair, merge, new) = loaded_before(db).await;
    let look = lease(&new).await;
    look.tend().await.expect_err("nobody confirmed the merge");
    look.release().await.expect("released");
    let eva = pair.eva_person;
    let identifiers = [
        (LOGIN, "NAT-EVA", "login"),
        (NATIONAL, "NAT-EVA", "NI"),
        (NATIONAL, "NAT-BEN", "NI"),
    ];
    let pseudonyms = of(db, eva).await;
    as_admin(rewritten(
        db,
        &new,
        (eva, "532"),
        (&identifiers, &pseudonyms),
    ))
    .await
    .expect("nothing is newly given");
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.binding_identifier \
          WHERE party_id = $1 AND issuer = $2 AND retired_at IS NULL",
    )
    .bind(eva)
    .bind(LOGIN)
    .fetch_one(&db.pool())
    .await
    .expect("the rows read");
    assert_eq!(rows, 1, "the commit wrote the row");
    (merge, new)
}

#[tokio::test]
async fn a_new_version_of_a_person_between_two_looks_opens_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let (merge, new) = Box::pin(written_since(&db)).await;

    let second = lease(&new).await;
    let refused = second.tend().await;

    assert!(
        matches!(&refused, Err(FillError::Unconfirmed { merges }) if *merges == [merge]),
        "{refused:?}"
    );
    assert_eq!(in_use(&new).await, Some(KeySpaceState::Pending));
}

#[tokio::test]
async fn a_new_version_of_a_person_before_a_refill_opens_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let (merge, new) = Box::pin(written_since(&db)).await;
    let party = ferroehr::db::domain_pool_from(&db.pool(), ferroehr::db::domain::Domain::Party);
    let both = mapping(&[FIRST, LOGIN]);

    let refused = refill(&party, &both, Duration::ZERO).await;

    assert!(
        matches!(&refused, Err(FillError::Unconfirmed { merges }) if *merges == [merge]),
        "{refused:?}"
    );
    assert_eq!(in_use(&new).await, Some(KeySpaceState::Pending));
    confirm(&new, Which::One(merge)).await;
    refill(&party, &both, Duration::ZERO)
        .await
        .expect("confirmed");
    assert_eq!(in_use(&new).await, Some(KeySpaceState::Active));
}

/// Without an issuer in the configuration the stored sign-ins bind nowhere after a refill.
#[tokio::test]
async fn a_refill_that_switches_no_portal_on_waits_for_nobody() {
    let db = testkit::db().await.expect("testkit database");
    let (_, _, new) = loaded_before(&db).await;
    let party = ferroehr::db::domain_pool_from(&db.pool(), ferroehr::db::domain::Domain::Party);

    refill(&party, &mapping(&[]), Duration::ZERO)
        .await
        .expect("it opens nothing");

    assert_eq!(in_use(&new).await, None);
}

#[tokio::test]
async fn an_issuer_added_later_waits_for_the_merges_its_sign_ins_open() {
    let db = testkit::db().await.expect("testkit database");
    let (_, merge, new) = loaded_before(&db).await;
    let second = lease(&new).await;
    let refused = second.tend().await.expect_err("nobody confirmed the merge");

    let FillError::Unconfirmed { merges } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(merges, &[merge]);
    assert_eq!(in_use(&new).await, Some(KeySpaceState::Pending));

    confirm(&new, Which::One(merge)).await;
    second.release().await.expect("released");
    let third = lease(&new).await;
    third.tend().await.expect("confirmed");
    assert_eq!(in_use(&new).await, Some(KeySpaceState::Active));
}

#[tokio::test]
async fn a_refill_keeps_the_sign_ins_in_use_and_waits_for_the_others() {
    let joined = Joined::signed_in_before().await;
    let pool = joined.db.pool();
    let party = ferroehr::db::domain_pool_from(&pool, ferroehr::db::domain::Domain::Party);
    let mapping = mapping(&[LOGIN]);
    let svc = crate::pmir_person::reopened(&joined.db)
        .await
        .with_binding_mapping(mapping.clone());
    confirm(&svc, Which::One(standing(&joined.db).await[0])).await;
    let portal = lease(&svc).await;
    portal.tend().await.expect("the portal is switched on");
    portal.release().await.expect("released");
    assert_eq!(in_use(&svc).await, Some(KeySpaceState::Active));
    joined.nobody_confirmed().await;
    let anew = || refill(&party, &mapping, Duration::ZERO);

    anew().await.expect("the sign-in was in use");
    sqlx::query("DELETE FROM party.binding_identifier WHERE party_id = $1")
        .bind(joined.pair.eva_person)
        .execute(&pool)
        .await
        .expect("it is not in use");
    let refused = anew().await;

    assert!(
        matches!(&refused, Err(FillError::Unconfirmed { merges }) if merges.len() == 1),
        "{refused:?}"
    );
}

/// The process of the session that waits for a lock the process `holder` has.
async fn waits_for(pool: &PgPool, holder: i32) -> i32 {
    for _ in 0..1200 {
        let waiter: Option<i32> = sqlx::query_scalar(
            "SELECT pid FROM pg_stat_activity \
              WHERE datname = current_database() AND $1 = ANY (pg_blocking_pids(pid)) LIMIT 1",
        )
        .bind(holder)
        .fetch_optional(pool)
        .await
        .expect("the waiting sessions read");
        if let Some(waiter) = waiter {
            return waiter;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("nobody waits for {holder}");
}

/// What opens Eva's `PERSON` to somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    Representation,
    SignIn,
}

/// The merge of Ben into Eva and what `opens` her `PERSON` come at the same moment: the one
/// that is `merge_first` or not stands in the middle of its transaction when the other one
/// comes, at a table a session of the case holds.
async fn at_once(opens: Opens, merge_first: bool) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
    let (pool, mia, eva) = (db.pool(), relative(&svc).await, pair.eva_person);
    let pseudonyms = of(&db, eva).await;
    let merge = pair.merge(&["NAT-EVA", "NAT-BEN"]);
    receive(&svc, "merge", &merge).await;
    let stops_at = match (merge_first, opens) {
        (true, _) => "LOCK TABLE party.pmir_merge IN SHARE MODE",
        (false, Opens::Representation) => "LOCK TABLE party.binding_representation IN SHARE MODE",
        (false, Opens::SignIn) => "LOCK TABLE party.binding_identifier IN SHARE MODE",
    };
    let mut conn = acquire(&pool).await.expect("a connection to hold with");
    let mut hold = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("the hold begins");
    sqlx::query(stops_at)
        .execute(&mut *hold)
        .await
        .expect("the table is held");
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *hold)
        .await
        .expect("its process");

    let merging = async { apply(&svc).await.expect("the message is due") };
    let opening = async {
        match opens {
            Opens::Representation => as_admin(represents(&svc, (mia, eva), ("GUARD", None)))
                .await
                .map(|_| ()),
            Opens::SignIn => {
                let identifiers = [(NATIONAL, "NAT-EVA", "NI"), (LOGIN, "sub-eva", "login")];
                let content = (identifiers.as_slice(), pseudonyms.as_slice());
                as_admin(rewritten(&db, &svc, (eva, "532"), content)).await
            }
        }
    };
    let released = async {
        let first = waits_for(&pool, holder).await;
        waits_for(&pool, first).await;
        hold.rollback().await.expect("the table is free");
    };
    let opened = if merge_first {
        let second = async {
            waits_for(&pool, holder).await;
            opening.await
        };
        let (_, opened, ()) = tokio::join!(merging, second, released);
        opened
    } else {
        let second = async {
            waits_for(&pool, holder).await;
            merging.await
        };
        let (opened, _, ()) = tokio::join!(opening, second, released);
        opened
    };

    if merge_first {
        assert!(opened.is_err(), "the merge is made and nobody confirmed it");
        pair.assert_merged(&db, &svc).await;
        assert!(
            !carries(&db, eva)
                .await
                .contains(&"login sub-eva".to_owned()),
            "the sign-in is not written"
        );
    } else {
        opened.expect("it came first");
        assert_eq!(waiting(&db).await, 1, "the merge waits");
        pair.assert_apart(&db, &svc).await;
    }
}

#[tokio::test]
async fn a_representation_that_waited_for_a_merge_is_refused() {
    Box::pin(at_once(Opens::Representation, true)).await;
}

#[tokio::test]
async fn a_merge_that_waited_for_a_representation_waits_for_an_administrator() {
    Box::pin(at_once(Opens::Representation, false)).await;
}

#[tokio::test]
async fn a_sign_in_that_waited_for_a_merge_is_refused() {
    Box::pin(at_once(Opens::SignIn, true)).await;
}

#[tokio::test]
async fn a_merge_that_waited_for_a_sign_in_waits_for_an_administrator() {
    Box::pin(at_once(Opens::SignIn, false)).await;
}

/// A commit takes the lock of its object and then the head. A merge that took the head first
/// would hold what the commit asks for next, while it waits for the commit itself.
#[tokio::test]
async fn a_merge_takes_the_locks_of_a_person_in_the_order_of_a_commit() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
    receive(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let pool = db.pool();
    let mut conn = acquire(&pool).await.expect("a connection to commit with");
    let mut commit = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a commit begins");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(pair.eva_person)
        .execute(&mut *commit)
        .await
        .expect("it takes the lock of its object");
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *commit)
        .await
        .expect("its process");
    let goes_on = async {
        waits_for(&pool, holder).await;
        let head = sqlx::query("SELECT FROM party.vo_head WHERE vo_id = $1 FOR UPDATE NOWAIT")
            .bind(pair.eva_person)
            .execute(&mut *commit)
            .await;
        commit.rollback().await.expect("it ends");
        head
    };

    let (_, head) = tokio::join!(apply(&svc), goes_on);

    head.expect("the merge does not hold the head yet");
    pair.assert_merged(&db, &svc).await;
}

/// Dan, whom the feed merges into Fay beside Ben and Eva: their merge, and nobody in it has a
/// sign-in.
async fn dan_into_fay(svc: &FerroEhrService) -> [ihe_iti::pmir::server::notification::Notice; 2] {
    let (dan, fay) = (
        Patient::registered(svc).await,
        Patient::registered(svc).await,
    );
    let known = [
        states(&dan.pix, &["NAT-DAN"], &[&dan.pseudonym]),
        states(&fay.pix, &["NAT-FAY"], &[&fay.pseudonym]),
    ];
    assert_eq!(
        worked_in(svc, "two-more", &known).await,
        Vec::<String>::new(),
        "both are known"
    );
    [
        crate::pmir_apart::merges(&dan.pix, &fay.pix),
        states(
            &fay.pix,
            &["NAT-FAY", "NAT-DAN"],
            &[&fay.pseudonym, &dan.pseudonym],
        ),
    ]
}

/// Who confirmed each merge that stands, by the merged patient's `PERSON`.
async fn confirmed(pool: &PgPool, merged: Uuid) -> Option<String> {
    sqlx::query_scalar(
        "SELECT confirmed_by FROM party.pmir_merge \
          WHERE merged_person = $1 AND reverted_by IS NULL",
    )
    .bind(merged)
    .fetch_one(pool)
    .await
    .expect("the merge stands")
}

/// The `PERSON`s merged, but for `other`.
async fn merged_beside(pool: &PgPool, other: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT merged_person FROM party.pmir_merge \
          WHERE merged_person <> $1 AND reverted_by IS NULL",
    )
    .bind(other)
    .fetch_one(pool)
    .await
    .expect("one more merge stands")
}

/// Ben into Eva was approved. By the time it is worked in the Registry has merged Eva into Fay
/// as well, which the message takes along and the administrator never saw.
#[tokio::test]
async fn an_approval_confirms_the_merge_that_was_looked_at_and_no_other() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    let fay = Patient::registered(&svc).await;
    let known = [states(&fay.pix, &["NAT-FAY"], &[&fay.pseudonym])];
    worked_in(&svc, "fay", &known).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = crate::pmir_approval_shown::shown(&svc).await;
    crate::pmir_approval_shown::approve(&svc, &one)
        .await
        .expect("approved");
    crate::pmir_registry::decided(&[
        crate::pmir_apart::merges(&pair.eva.pix, &fay.pix),
        states(
            &fay.pix,
            &["NAT-FAY", "NAT-EVA", "NAT-BEN"],
            &[&fay.pseudonym, &pair.eva.pseudonym, &pair.ben.pseudonym],
        ),
    ]);

    let applied = apply(&svc).await;

    let pool = db.pool();
    assert_eq!(standing(&db).await.len(), 2, "both are made: {applied:?}");
    assert_eq!(
        confirmed(&pool, pair.ben_person).await,
        Some(operator().subject)
    );
    assert_eq!(
        confirmed(&pool, pair.eva_person).await,
        None,
        "nobody looked at it"
    );
}

/// The store of an earlier candidate: a merge that was approved, one nobody was asked about,
/// and a sign-in on the survivor of the first.
#[tokio::test]
async fn the_upgrade_confirms_what_was_approved_and_nothing_else() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let other = dan_into_fay(&svc).await;
    worked_in(&svc, "other", &other).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = crate::pmir_approval_shown::shown(&svc).await;
    crate::pmir_approval_shown::approve(&svc, &one)
        .await
        .expect("approved");
    apply(&svc).await;
    let (pool, sign_in) = (db.pool(), "login NAT-EVA".to_owned());
    for back in [
        "ALTER TABLE party.pmir_merge DROP COLUMN confirmed_by, DROP COLUMN confirmed_at, \
           DROP COLUMN confirm_reason, DROP COLUMN refused_at, DROP COLUMN seal",
        "DELETE FROM party._sqlx_migrations WHERE description = 'merge confirmed'",
    ] {
        let done = sqlx::query(back).execute(&pool).await;
        done.expect("the store goes back to the candidate's");
    }

    ferroehr::db::run_migrations(&pool)
        .await
        .expect("the store is upgraded");

    let dan = merged_beside(&pool, pair.ben_person).await;
    assert_eq!(
        confirmed(&pool, pair.ben_person).await,
        Some(operator().subject)
    );
    assert_eq!(confirmed(&pool, dan).await, None, "nobody was asked");
    assert!(carries(&db, pair.eva_person).await.contains(&sign_in));
}

/// A `PERSON` no merge is about costs a commit of it nothing, and a representation of it one
/// statement.
#[tokio::test]
async fn the_question_costs_one_statement_at_a_representation_and_none_elsewhere() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let one = Patient::registered(&svc).await;
    let login = [(LOGIN, "sub-one", "login"), (NATIONAL, "NAT-ONE", "NI")];
    let mia = relative(&svc).await;
    let own = person(&svc, &one, &login).await;
    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the statement counts reset");

    let pseudonyms = [one.pseudonym.clone()];
    as_admin(rewritten(&db, &svc, (own, "532"), (&login, &pseudonyms)))
        .await
        .expect("the PERSON is revised");
    let revised = statements_like(&pool, "%pmir_merge%").await;
    as_admin(represents(&svc, (mia, own), ("GUARD", None)))
        .await
        .expect("nothing was merged");
    let represented = statements_like(&pool, "%pmir_merge%").await;
    let held = statements_like(&pool, "%FROM vo_head%FOR SHARE%").await;

    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
    assert_eq!(revised, 0, "nothing new is given");
    assert_eq!(represented, 1, "one statement");
    assert_eq!(held, 1, "and it holds the PERSON as well");
}

#[tokio::test]
async fn a_sign_in_on_a_person_without_a_merge_is_given_as_before() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;

    signs_in(&db, &svc, pair.eva_person, "sub-eva")
        .await
        .expect("nothing was merged");

    pair.assert_apart(&db, &svc).await;
}
