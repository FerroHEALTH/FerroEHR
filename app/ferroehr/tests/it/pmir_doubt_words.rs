// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom each word of the Registry is about, and what holds between the messages (#8840):
//! a word about a pseudonym in question is the word of the `Patient` that carries it, a
//! pseudonym nobody can ever place keeps its notice and its restriction, and no order of
//! the messages opens a record without the restriction of its patient. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use sqlx::Connection as _;
use uuid::Uuid;

use crate::erasure_beside_commit::wait;
use crate::extract_parties::extract_of;
use crate::fixtures::{create_ehr_subject, record_notices};
use crate::import_commit_rules::{folder_item, import};
use crate::patient_index::NATIONAL;
use crate::pmir_apart::unknown;
use crate::pmir_doubt::{ANSWERED, ASKED, Two, in_question, upgraded};
use crate::pmir_doubt_record::{
    apart, asked_in_place, erases, kept, refuses, restricted, restricts, takes_again, writes,
};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::retry;
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::{receive, trc};
use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::types::SubjectRef;

/// The two apart, the doubtful pseudonym at the first, and no word of a question yet.
pub(crate) async fn without_a_word(svc: &FerroEhrService) -> Two {
    let two = Two::as_one(svc).await;
    let apart = [
        states(&two.first, &["NAT-A"], &[&two.doubtful]),
        states(&two.second, &["NAT-B"], &[&two.of_second]),
    ];
    receive(svc, "numbers", &apart).await;
    applied(svc).await;
    let reached = two.reached(svc).await;
    assert_eq!(reached, [vec![two.ehr], vec![]], "it is the first one's");
    two
}

/// The second one's `Patient`, which says `state` of the doubtful pseudonym.
fn of_the_second(two: &Two, state: &str, since: &str) -> Notice {
    let patient = states(&two.second, &["NAT-B"], &[&two.of_second]);
    in_question(patient, &two.doubtful, (state, since))
}

/// The first one's `Patient`, who has the doubtful pseudonym and says `state` of it.
fn of_the_first(two: &Two, state: &str, since: &str) -> Notice {
    let patient = states(&two.first, &["NAT-A"], &[&two.doubtful]);
    in_question(patient, &two.doubtful, (state, since))
}

/// The record of the second one's own.
async fn own_of_the_second(svc: &FerroEhrService, two: &Two) -> EhrId {
    let subject = SubjectRef::person(&two.of_second, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    own
}

/// Whether who opens `ehr` is told that it is in doubt.
async fn told(svc: &FerroEhrService, ehr: EhrId) -> bool {
    record_notices(svc, ehr).await.in_doubt_since.is_some()
}

/// Receives `message` alone and holds that the first one's record stays open, with the
/// notice and for new documents, from the receipt on.
async fn assert_stays_open(svc: &FerroEhrService, two: &Two, message: &[Notice]) {
    receive(svc, "second-alone", message).await;
    assert_eq!(two.reached(svc).await, [vec![two.ehr], vec![]], "received");
    applied(svc).await;
    assert_eq!(two.reached(svc).await, [vec![two.ehr], vec![]], "applied");
    assert!(told(svc, two.ehr).await, "until its own patient is heard");
    writes(svc, two.ehr).await.expect("it takes new documents");
}

#[tokio::test]
async fn a_question_told_by_the_other_patient_first_closes_no_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    assert_stays_open(&svc, &two, &[of_the_second(&two, "open", ASKED)]).await;

    receive(&svc, "first", &[of_the_first(&two, "open", ASKED)]).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![]]);
    assert!(told(&svc, two.ehr).await, "nobody has answered it");
}

#[tokio::test]
async fn an_answer_told_by_the_other_patient_first_closes_no_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    assert_stays_open(
        &svc,
        &two,
        &[of_the_second(&two, "other-patient", ANSWERED)],
    )
    .await;

    receive(
        &svc,
        "first",
        &[of_the_first(&two, "this-patient", ANSWERED)],
    )
    .await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![]]);
    assert!(!told(&svc, two.ehr).await, "it is answered");
}

#[tokio::test]
async fn the_other_patient_told_last_closes_no_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    receive(
        &svc,
        "first",
        &[of_the_first(&two, "this-patient", ANSWERED)],
    )
    .await;
    applied(&svc).await;

    let second = [of_the_second(&two, "other-patient", ANSWERED)];
    receive(&svc, "second", &second).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![]]);
    assert!(!told(&svc, two.ehr).await, "it stays answered");
}

/// A load states 50 patients a message, by the id of the person.
#[tokio::test]
async fn a_load_of_more_than_one_message_closes_no_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let mut load = vec![of_the_second(&two, "other-patient", ANSWERED)];
    load.extend((1..50).map(|n| states(&unknown(), &[&format!("NAT-{n}")], &[])));
    assert_stays_open(&svc, &two, &load).await;

    let rest = [
        states(&unknown(), &["NAT-50"], &[]),
        of_the_first(&two, "this-patient", ANSWERED),
    ];
    receive(&svc, "rest", &rest).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![]]);
    assert!(!told(&svc, two.ehr).await, "it is answered");
}

#[tokio::test]
async fn a_pseudonym_leaves_the_patient_whose_own_word_lacks_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let patient = states(&two.first, &["NAT-A"], &[&two.of_first]);
    let word = in_question(patient, &two.doubtful, ("open", ASKED));
    receive(&svc, "first-alone", &[word]).await;
    assert_eq!(two.reached(&svc).await, [vec![], vec![]], "received");
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![], vec![]], "applied");
}

/// The Registry says so once nobody can tell any more: documents of both stand in it.
#[tokio::test]
async fn a_record_nobody_can_place_keeps_its_notice() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let own = own_of_the_second(&svc, &two).await;
    receive(
        &svc,
        "neither",
        &two.at_neither(Some(("neither", ANSWERED))),
    )
    .await;
    applied(&svc).await;

    assert!(told(&svc, own).await, "documents of theirs are missing");
    assert!(told(&svc, two.ehr).await, "documents of both stand in it");
    let first = SubjectRef::person(&two.of_first, crate::ehr_index_ihe::CLINICAL);
    let new = create_ehr_subject(&svc, &first).await;
    assert!(told(&svc, new).await, "of the first one's too");
    let refused = writes(&svc, two.ehr).await.expect_err("it stays closed");
    assert!(
        matches!(&refused, ServiceError::Conflict(why) if why.to_string().contains("nobody can tell")),
        "{refused}"
    );
}

#[tokio::test]
async fn a_record_nobody_can_place_keeps_the_restriction_it_follows() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let own = own_of_the_second(&svc, &two).await;
    restricts(&svc, own).await;
    receive(
        &svc,
        "neither",
        &two.at_neither(Some(("neither", ANSWERED))),
    )
    .await;
    applied(&svc).await;
    assert!(restricted(&db.pool(), two.ehr).await);
}

/// v6.0.0-rc21 refused the answer and kept nothing of what it says, and the clinical
/// store does not take the restriction when it is retried.
#[tokio::test]
async fn an_answer_refused_before_the_upgrade_opens_no_record_without_its_restriction() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let own = own_of_the_second(&svc, &two).await;
    restricts(&svc, own).await;
    receive(&svc, "answer", &two.the_seconds()).await;
    for statement in [
        "UPDATE party.pmir_message SET state = 'refused', reason = 'pseudonym-held', \
         refused_at = now(), attempts = 1 WHERE message_id = 'answer'",
        "DELETE FROM party.pmir_question",
        "DELETE FROM party.pmir_suppression",
        "DELETE FROM clinical.restriction WHERE follows IS NOT NULL",
        "DELETE FROM clinical.record_doubt",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("the store as it was");
    }
    upgraded(&db).await;
    refuses(&db.pool(), "clinical.restriction", "true").await;

    retry(&svc, "answer").await.expect("queued again");
    let opens = async || two.reached(&svc).await.concat().contains(&two.ehr);
    assert!(!opens().await, "from the retry");
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");
    assert!(!opens().await, "it stays closed");

    takes_again(&db.pool()).await;
    applied(&svc).await;
    assert!(trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));
    assert!(restricted(&db.pool(), two.ehr).await);
}

#[tokio::test]
async fn a_restriction_asked_for_while_the_answer_waits_reaches_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let own = own_of_the_second(&svc, &two).await;
    refuses(&db.pool(), "party.binding_record_subject", "true").await;
    receive(&svc, "answer", &two.the_seconds()).await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");
    restricts(&svc, own).await;
    assert!(restricted(&db.pool(), two.ehr).await, "at once");

    takes_again(&db.pool()).await;
    applied(&svc).await;
    assert!(trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));
    assert!(restricted(&db.pool(), two.ehr).await, "when it opens");
}

/// From the receipt, not only from the apply.
#[tokio::test]
async fn a_parting_that_waits_closes_the_record_for_new_documents() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    own_of_the_second(&svc, &two).await;
    receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    let refused = writes(&svc, two.ehr).await.expect_err("nobody knows whose");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused}");
}

#[tokio::test]
async fn a_parting_that_waits_restricts_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let own = own_of_the_second(&svc, &two).await;
    restricts(&svc, own).await;
    receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    assert!(restricted(&db.pool(), two.ehr).await);
}

/// Erases the first patient, with the record under the doubtful pseudonym.
async fn erases_the_first(svc: &FerroEhrService, db: &testkit::TestDb, two: &Two) {
    svc.admin_ehr_delete(two.ehr).await.expect("the EHR");
    erases(svc, &db.pool(), &two.doubtful).await;
}

#[tokio::test]
async fn an_erasure_after_the_other_patients_word_leaves_no_pseudonym() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let word = [of_the_second(&two, "other-patient", ANSWERED)];
    receive(&svc, "second", &word).await;
    applied(&svc).await;

    erases_the_first(&svc, &db, &two).await;
    svc.settle_records_in_doubt().await.expect("the next look");
    assert_eq!(kept(&db.pool(), &two.doubtful).await, 0);
}

#[tokio::test]
async fn an_erasure_before_the_other_patients_word_leaves_no_pseudonym() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    erases_the_first(&svc, &db, &two).await;

    let word = [of_the_second(&two, "other-patient", ANSWERED)];
    receive(&svc, "second", &word).await;
    applied(&svc).await;
    svc.settle_records_in_doubt().await.expect("the next look");
    assert_eq!(kept(&db.pool(), &two.doubtful).await, 0);
}

#[tokio::test]
async fn an_import_brings_no_new_document_into_a_record_in_doubt() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let refused = import(&svc, two.ehr, &[folder_item(Uuid::now_v7(), 1)])
        .await
        .expect_err("nobody knows whose");
    assert!(
        matches!(&refused, ServiceError::Conflict(why) if why.to_string().contains("which of two patients")),
        "{refused}"
    );
}

/// The key of the lock a look holds.
const LOOK_LOCK: i64 = 0x706d_6964;

/// One that has to wait reads what the party store holds once it runs.
#[tokio::test]
async fn a_look_that_waits_for_another_writes_nothing_older() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let pool = db.pool();
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut other = conn.begin().await.expect("another look");
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(LOOK_LOCK)
        .execute(&mut *other)
        .await
        .expect("it holds the lock");
    let changed = async {
        assert!(wait(&pool, 1).await, "the look waits");
        sqlx::query("UPDATE party.pmir_question SET state = 'nobody', holder_pix = NULL")
            .execute(&pool)
            .await
            .expect("the question changes");
        other.commit().await.expect("the other look ends");
    };
    let (looked, ()) = tokio::join!(svc.settle_records_in_doubt(), changed);
    looked.expect("it looks");

    let standing: String =
        sqlx::query_scalar("SELECT standing FROM clinical.record_doubt WHERE value = lower($1)")
            .bind(&two.doubtful)
            .fetch_one(&pool)
            .await
            .expect("the record");
    assert_eq!(standing, "nobody");
}

#[tokio::test]
async fn a_record_whose_answer_is_not_applied_is_listed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    refuses(&db.pool(), "party.binding_record_subject", "true").await;
    receive(&svc, "answer", &two.the_seconds()).await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");
    let listed = async || {
        let list = svc.pmir_refused().await.expect("the list");
        serde_json::to_value(list).expect("it writes")["records_in_doubt"].clone()
    };
    assert_eq!(listed().await[0]["to_do"], "answer-not-applied");

    takes_again(&db.pool()).await;
    applied(&svc).await;
    assert_eq!(listed().await, serde_json::json!([]), "it is applied");
}

#[tokio::test]
async fn an_import_into_a_record_its_patient_still_has_tells_the_doubt() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = asked_in_place(&svc).await;
    let extract = extract_of(&[folder_item(Uuid::now_v7(), 1)]);
    let notices = Box::pin(svc.import_ehr_extract(two.ehr, extract, &Unscoped))
        .await
        .expect("it lands");
    assert!(notices.in_doubt_since.is_some());
}
