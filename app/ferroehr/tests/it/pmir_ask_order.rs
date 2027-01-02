// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! In which order the Registry is asked who else has a patient's numbers, and when what it
//! answered is told (#8879). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: our own design.

use std::time::Duration;

use ferroehr::service::demographic::identity_feed::ask::{Asked, Round};
use wiremock::ResponseTemplate;

use crate::outbox_feed::statements_like;
use crate::pmir_apart::unknown;
use crate::pmir_ask::{answers_for, asked};
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, both, told, unrecorded};
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::receive;
use crate::pmir_registry::{registry, searched};

/// Whether the patient `pix` is still to ask about.
async fn is_marked(db: &testkit::TestDb, pix: &str) -> bool {
    sqlx::query_scalar(
        "SELECT numbers_to_ask_since IS NOT NULL FROM party.pmir_identity WHERE pix_id = $1",
    )
    .bind(pix)
    .fetch_one(&db.pool())
    .await
    .expect("the mark")
}

/// The upgrade puts each patient who is marked now behind those the feed marks later.
async fn upgraded(db: &testkit::TestDb) {
    let migration = include_str!("../../migrations/party/0056_feed_asked_first.sql");
    let (_, mark) = migration
        .split_once("UPDATE pmir_identity")
        .expect("the marking");
    let (mark, _) = mark.split_once(';').expect("the end of it");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE party.pmir_identity{mark}"
    )))
    .execute(&db.pool())
    .await
    .expect("the upgrade");
}

#[tokio::test]
async fn a_patient_the_feed_marks_is_asked_about_before_those_the_upgrade_marked() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    upgraded(&db).await;
    receive(&svc, "second", &two.second(&["NAT-B"])).await;
    applied(&svc).await;

    let registry = registry().await;
    let mut round = Round::default();
    let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round)).await;
    assert!(matches!(step, Ok(Asked::One)), "{step:?}");
    assert!(!is_marked(&db, &two.second.0).await, "the feed's first");
    assert!(is_marked(&db, &two.first.0).await, "the upgrade's waits");

    assert_eq!(asked(&svc, &mut round).await, Some(Asked::All));
    assert!(!is_marked(&db, &two.first.0).await, "and has their turn");
}

/// A patient the upgrade marked whom a message gives a number is the feed's from then on.
#[tokio::test]
async fn a_new_number_brings_a_patient_of_the_upgrade_forward() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    upgraded(&db).await;
    receive(&svc, "added", &two.second(&["NAT-B", "NAT-C"])).await;
    applied(&svc).await;

    let registry = registry().await;
    let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut Round::default())).await;
    assert!(matches!(step, Ok(Asked::One)), "{step:?}");
    assert!(!is_marked(&db, &two.second.0).await, "they have a new one");
    assert!(is_marked(&db, &two.first.0).await);
}

/// And they take that place in a round that is under way, behind whom it was asked about.
#[tokio::test]
async fn a_new_number_brings_a_patient_forward_in_the_round_under_way() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let third = unknown();
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    receive(&svc, "third", &[states(&third, &["NAT-C"], &[&unknown()])]).await;
    applied(&svc).await;
    upgraded(&db).await;
    receive(&svc, "added", &two.first(&["NAT-A", "NAT-D"])).await;
    applied(&svc).await;

    let registry = registry().await;
    let mut round = Round::default();
    let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round)).await;
    assert!(matches!(step, Ok(Asked::One)), "{step:?}");
    assert!(!is_marked(&db, &two.first.0).await, "the feed's first");

    sqlx::query(
        "UPDATE party.pmir_identity SET numbers_to_ask_since = '2026-01-01T00:00:00Z' \
          WHERE numbers_to_ask_behind",
    )
    .execute(&db.pool())
    .await
    .expect("the upgrade was long ago");
    let pool = db.pool();
    let pseudonym: String = sqlx::query_scalar(
        "SELECT b.subject_id FROM party.binding_record_subject b \
           JOIN party.pmir_identity i ON i.person_id = b.holder_id WHERE i.pix_id = $1",
    )
    .bind(&third)
    .fetch_one(&pool)
    .await
    .expect("the third one's pseudonym");
    receive(
        &svc,
        "more",
        &[states(&third, &["NAT-C", "NAT-E"], &[&pseudonym])],
    )
    .await;
    applied(&svc).await;
    let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round)).await;
    assert!(matches!(step, Ok(Asked::One)), "{step:?}");
    assert!(!is_marked(&db, &third).await, "they have a new one");
    assert!(is_marked(&db, &two.second.0).await, "the upgrade's waits");
}

/// A patient of the feed without an answer is asked about again while there are others the
/// upgrade marked still to ask about.
#[tokio::test]
async fn a_patient_of_the_feed_without_an_answer_does_not_wait_for_all_of_the_upgrades() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    // Without a number each, so the Registry is asked nothing about them.
    sqlx::query(
        "INSERT INTO party.pmir_identity (pix_id, person_id, numbers_to_ask_since) \
         SELECT gen_random_uuid()::text, gen_random_uuid(), now() FROM generate_series(1, 150)",
    )
    .execute(&db.pool())
    .await
    .expect("the patients of the upgrade");
    upgraded(&db).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;

    let registry = registry().await;
    let mut round = Round::default();
    searched(Some(ResponseTemplate::new(403)));
    let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round)).await;
    searched(None);
    assert!(step.is_err(), "no answer: {step:?}");
    let mut steps = 0;
    while is_marked(&db, &two.first.0).await {
        let step = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round)).await;
        assert!(matches!(step, Ok(Asked::One)), "{step:?}");
        steps += 1;
    }
    assert_eq!(steps, 101, "after a hundred of the upgrade's");
}

/// How often a round with two answers that name somebody looks into the records in doubt, when
/// a look is due `every` so long.
async fn looks_of_a_round(every: Duration) -> i64 {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let other = unknown();
    receive(&svc, "alone", &[unrecorded(&other, &["NAT-N", "NAT-O"])]).await;
    applied(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B", "NAT-O"])).await;
    applied(&svc).await;

    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the statement counts reset");
    let registry = registry().await;
    let mut round = Round::default();
    let asking = svc.pmir_ask_round(&registry.subscription, &mut round, every);
    let ended = Box::pin(asking).await.expect("the Registry answers");
    assert_eq!(ended, Asked::All, "everybody has an answer");
    let looks = statements_like(&pool, "%FROM pmir_question q ORDER BY q.id%").await;
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
    assert_eq!(both(&svc).await.len(), 2, "each number is of two");
    for ehr in [two.first.2, two.second.2] {
        assert!(told(&svc, ehr).await, "whoever reads either is told");
    }
    looks
}

/// The records in doubt are looked into once for all that one round heard.
#[tokio::test]
async fn a_round_looks_into_the_doubts_once() {
    assert_eq!(looks_of_a_round(Duration::MAX).await, 1);
}

/// A long round tells what it heard before it ends, each time a look is due.
#[tokio::test]
async fn a_long_round_looks_into_the_doubts_before_it_ends() {
    assert_eq!(looks_of_a_round(Duration::ZERO).await, 2);
}

/// What a round heard is told too when the Registry stops answering before its end.
#[tokio::test]
async fn a_round_that_fails_tells_what_it_heard() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "alone", &[unrecorded(&unknown(), &["NAT-N"])]).await;
    applied(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-N"])).await;
    applied(&svc).await;
    let silent = ["NAT-1", "NAT-2", "NAT-3"];
    let three = silent.map(|number| states(&unknown(), &[number], &[&unknown()]));
    receive(&svc, "three", &three).await;
    applied(&svc).await;
    let registry = registry().await;
    for number in silent {
        answers_for(&registry, number, |_| ResponseTemplate::new(403)).await;
    }
    let ended = svc
        .pmir_ask_round(&registry.subscription, &mut Round::default(), Duration::MAX)
        .await;
    assert!(ended.is_err(), "{ended:?}");
    assert!(told(&svc, two.first.2).await, "the first one's answer");
}
