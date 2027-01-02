// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who else the Registry states a number for that a `PERSON` got (#8863). A patient
//! without a `PERSON` whom it was stated for first left nothing behind here, so the
//! Registry is asked. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: our own design.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, Request, ResponseTemplate};

use crate::access_path_metrics::{recorder, sample};
use crate::patient_index::NATIONAL;
use crate::pmir_apart::unknown;
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, both, told, unrecorded};
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::{receive, trc};
use crate::pmir_registry::{Registry, found, registry, searched, searches};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::ask::{Asked, Round};
use ferroehr::telemetry::metrics::PMIR_NUMBERS_TO_ASK;

/// The Registry is asked about each marked patient, until the round ends or it does not
/// answer; how it ended, `None` without an answer.
pub(crate) async fn asked(svc: &FerroEhrService, round: &mut Round) -> Option<Asked> {
    let registry = registry().await;
    loop {
        match Box::pin(svc.pmir_ask_next(&registry.subscription, round)).await {
            Ok(Asked::One) => {}
            Ok(ended) => return Some(ended),
            Err(_) => return None,
        }
    }
}

/// How many patients are marked.
async fn marked(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM party.pmir_identity WHERE numbers_to_ask_since IS NOT NULL",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the marks")
}

/// The Registry states NAT-N for a patient without a record, and then for one with a
/// record.
async fn stated_first_and_alone(svc: &FerroEhrService) -> (Shared, String) {
    let two = Shared::new(svc).await;
    let other = unknown();
    receive(svc, "alone", &[unrecorded(&other, &["NAT-N"])]).await;
    applied(svc).await;
    receive(svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(svc).await;
    (two, other)
}

/// Whoever reads the record the number opens is told, and an operator sees both.
#[tokio::test]
async fn a_number_stated_first_for_a_patient_without_a_person_is_told_once_asked() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, other) = stated_first_and_alone(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [two.first.2]);
    assert_eq!(
        asked(&svc, &mut Round::default()).await,
        Some(Asked::All),
        "it answers"
    );
    assert_eq!(both(&svc).await, [(Some(two.first.0.clone()), vec![other])]);
    assert!(told(&svc, two.first.2).await, "it can be the other one's");
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [two.first.2]);
}

/// The message is applied without an answer, and the patient is asked about again until
/// there is one; the gauge counts them meanwhile.
#[tokio::test]
async fn a_registry_without_an_answer_is_asked_again() {
    let telemetry = recorder();
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, other) = stated_first_and_alone(&svc).await;
    let counted = async || {
        svc.pmir_to_ask_count().await.expect("the store answers");
        let rendered = telemetry.render_prometheus().expect("the metrics render");
        sample(&rendered, PMIR_NUMBERS_TO_ASK)
    };
    let mut round = Round::default();
    searched(Some(ResponseTemplate::new(403)));
    assert_eq!(asked(&svc, &mut round).await, None, "it refuses");
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [two.first.2]);
    assert_eq!(both(&svc).await, [], "nothing is known of another one");
    assert_eq!(counted().await, 1);

    searched(None);
    asked(&svc, &mut round).await;
    asked(&svc, &mut round).await;
    assert_eq!(both(&svc).await, [(Some(two.first.0), vec![other])]);
    assert_eq!(counted().await, 0);
}

/// One the Registry refuses to answer for keeps nobody else waiting, and has their turn in
/// the next round.
#[tokio::test]
async fn a_patient_without_an_answer_holds_up_no_other_one() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    assert_eq!(marked(&db).await, 2);

    let mut round = Round::default();
    searched(Some(ResponseTemplate::new(403)));
    assert_eq!(asked(&svc, &mut round).await, None, "it refuses");
    searched(None);
    assert_eq!(asked(&svc, &mut round).await, Some(Asked::All));
    assert_eq!(marked(&db).await, 1, "the second one has an answer");
    assert_eq!(asked(&svc, &mut round).await, Some(Asked::All));
    assert_eq!(marked(&db).await, 0, "and the first one");
}

/// An answer that does not read leaves the patient marked, and the round says so.
#[tokio::test]
async fn an_answer_that_does_not_read_leaves_the_patient_to_ask() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    let nonsense = ResponseTemplate::new(200)
        .set_body_string("{}")
        .insert_header("content-type", "application/fhir+json");
    searched(Some(nonsense));
    let ended = asked(&svc, &mut Round::default()).await;
    searched(None);
    assert_eq!(ended, Some(Asked::Unanswered));
    assert_eq!(marked(&db).await, 1);
}

/// A patient without a `PERSON` leaves no number here, whether or not the Registry is
/// asked, and none of a number that is one patient's.
#[tokio::test]
async fn no_number_of_a_patient_without_a_person_is_kept_while_nobody_else_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "alone", &[unrecorded(&unknown(), &["NAT-N"])]).await;
    applied(&svc).await;
    assert_eq!(marked(&db).await, 0, "they have no PERSON");
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    assert_eq!(asked(&svc, &mut Round::default()).await, Some(Asked::All));
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM party.pmir_number_claim")
        .fetch_one(&db.pool())
        .await
        .expect("the claims");
    assert_eq!(kept, 0);
}

/// One search for each number of a `PERSON` that got one, and none for a message that
/// brings it no number.
#[tokio::test]
async fn the_registry_is_asked_once_for_a_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-C"])).await;
    applied(&svc).await;
    searches();
    let mut round = Round::default();
    assert_eq!(asked(&svc, &mut round).await, Some(Asked::All));
    assert_eq!(searches(), 2, "one for each number");
    receive(&svc, "again", &two.first(&["NAT-A", "NAT-C"])).await;
    applied(&svc).await;
    searches();
    assert_eq!(asked(&svc, &mut round).await, Some(Asked::All));
    assert_eq!(searches(), 0, "the PERSON has them already");
}

/// A message about the patient that waits to be applied can say otherwise than the answer,
/// so they are asked about again after it.
#[tokio::test]
async fn an_answer_beside_a_message_that_waits_is_not_taken() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, other) = stated_first_and_alone(&svc).await;
    receive(&svc, "waits", &two.first(&["NAT-A"])).await;
    asked(&svc, &mut Round::default()).await;
    assert_eq!(both(&svc).await, [], "the number is about to leave them");
    applied(&svc).await;
    asked(&svc, &mut Round::default()).await;
    assert_eq!(both(&svc).await, [], "it is {other}'s alone");
    assert_eq!(marked(&db).await, 0);
}

/// The upgrade marks each patient who has a `PERSON`, since an earlier release asked about
/// none.
#[tokio::test]
async fn the_upgrade_marks_each_patient_with_a_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, other) = stated_first_and_alone(&svc).await;
    sqlx::query("UPDATE party.pmir_identity SET numbers_to_ask_since = NULL")
        .execute(&db.pool())
        .await
        .expect("the store as it was");
    let migration = include_str!("../../migrations/party/0050_number_to_ask.sql");
    let (_, mark) = migration
        .split_once("UPDATE pmir_identity")
        .expect("the marking");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE party.pmir_identity{mark}"
    )))
    .execute(&db.pool())
    .await
    .expect("the upgrade");
    assert_eq!(marked(&db).await, 1, "the one with a PERSON");
    asked(&svc, &mut Round::default()).await;
    assert_eq!(both(&svc).await, [(Some(two.first.0), vec![other])]);
}

/// The Registry answers a search for `number` with `answer`, and each other one as before.
pub(crate) async fn answers_for(
    registry: &Registry,
    number: &str,
    answer: impl Fn(&Request) -> ResponseTemplate + Send + Sync + 'static,
) {
    Mock::given(method("POST"))
        .and(path("/fhir/Patient/_search"))
        .and(body_string_contains(number))
        .respond_with(answer)
        .with_priority(1)
        .mount(&registry.server)
        .await;
}

/// A number that reaches the patient's `PERSON` while the Registry is being asked about the
/// ones they had is asked about as well.
#[tokio::test]
async fn a_number_added_while_its_patient_is_asked_about_is_asked_about_too() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let other = unknown();
    receive(&svc, "alone", &[unrecorded(&other, &["NAT-N"])]).await;
    applied(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    receive(&svc, "added", &two.first(&["NAT-A", "NAT-N"])).await;

    let registry = registry().await;
    let (asks, mut asked_now) = tokio::sync::mpsc::unbounded_channel();
    let (lets_go, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    answers_for(&registry, "NAT-A", move |request| {
        let _told = asks.send(());
        let _let_go = held.lock().unwrap_or_else(PoisonError::into_inner).recv();
        found(&request.body)
    })
    .await;
    let mut round = Round::default();
    let asking = Box::pin(svc.pmir_ask_next(&registry.subscription, &mut round));
    let adding = async {
        asked_now.recv().await.expect("the Registry is asked");
        applied(&svc).await;
        lets_go.send(()).expect("the answer waits");
    };
    let (step, ()) = tokio::join!(asking, adding);
    assert!(matches!(step, Ok(Asked::One)), "{step:?}");
    assert_eq!(marked(&db).await, 1, "the new number was not asked about");

    asked(&svc, &mut Round::default()).await;
    assert_eq!(both(&svc).await, [(Some(two.first.0), vec![other])]);
    assert_eq!(marked(&db).await, 0);
}

/// One patient the Registry refuses to answer for does not end the round.
#[tokio::test]
async fn a_round_goes_on_after_a_patient_without_an_answer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    let registry = registry().await;
    answers_for(&registry, "NAT-A", |_| ResponseTemplate::new(403)).await;
    let ended = svc
        .pmir_ask_round(&registry.subscription, &mut Round::default(), Duration::MAX)
        .await;
    assert!(matches!(ended, Ok(Asked::Unanswered)), "{ended:?}");
    assert_eq!(marked(&db).await, 1, "the second one has an answer");
}

/// A Registry that answers for nobody is left alone after three patients in a row.
#[tokio::test]
async fn a_registry_that_answers_for_nobody_is_left_alone() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let four = ["NAT-1", "NAT-2", "NAT-3", "NAT-4"]
        .map(|number| states(&unknown(), &[number], &[&unknown()]));
    receive(&svc, "four", &four).await;
    applied(&svc).await;
    assert_eq!(marked(&db).await, 4);
    let registry = registry().await;
    searched(Some(ResponseTemplate::new(403)));
    searches();
    let ended = svc
        .pmir_ask_round(&registry.subscription, &mut Round::default(), Duration::MAX)
        .await;
    searched(None);
    assert!(ended.is_err(), "{ended:?}");
    assert_eq!(searches(), 3);
}

/// The gauge counts who is still to ask about from the first patient of a round on.
#[tokio::test]
async fn the_gauge_counts_while_a_round_is_under_way() {
    let telemetry = recorder();
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    let registry = registry().await;
    let meanwhile = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&meanwhile);
    answers_for(&registry, "NAT-A", move |request| {
        let rendered = telemetry.render_prometheus().unwrap_or_default();
        *seen.lock().unwrap_or_else(PoisonError::into_inner) = rendered;
        found(&request.body)
    })
    .await;
    let ended = svc
        .pmir_ask_round(&registry.subscription, &mut Round::default(), Duration::MAX)
        .await;
    assert!(matches!(ended, Ok(Asked::All)), "{ended:?}");
    let rendered = meanwhile.lock().expect("the metrics as they were").clone();
    assert_eq!(sample(&rendered, PMIR_NUMBERS_TO_ASK), 1);
}
