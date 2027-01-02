// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person answers that a record is of a patient somebody represents (#8847), and the
//! pseudonym then waits for an administrator (#8867). The patient is read back once for it.
//! No openEHR spec governs it: our own design.

use uuid::Uuid;

use crate::pmir_approval_shown::{approve, is_represented, shown};
use crate::pmir_doubt::Two;
use crate::pmir_doubt_answer::answers;
use crate::pmir_doubt_taken::{apart_in_silence, withdraws};
use crate::pmir_person::{consumer, states, versions};
use crate::pmir_refusals::apply;
use crate::pmir_registry::{decided, registry};
use crate::pmir_waiting::waiting;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::approval::Decided;
use ihe_iti::pmir::server::notification::Notice;

/// Three looks of the applier at what persons answered, each with the messages it makes.
async fn looks(svc: &FerroEhrService) {
    let registry = registry().await;
    for _ in 0..3 {
        Box::pin(svc.pmir_read_answered(&registry.subscription))
            .await
            .expect("the Registry answers");
        while apply(svc).await.is_some() {}
    }
}

/// How many messages a reading back made.
async fn read_back(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.pmir_message WHERE origin = 'read-back'")
        .fetch_one(&db.pool())
        .await
        .expect("the messages read")
}

/// The record in doubt, answered to be of the second patient, whom somebody represents.
async fn answered_for_the_represented(db: &testkit::TestDb, svc: &FerroEhrService) -> Two {
    let two = apart_in_silence(svc).await;
    let second: Uuid =
        sqlx::query_scalar("SELECT person_id FROM party.pmir_identity WHERE pix_id = $1")
            .bind(&two.second)
            .fetch_one(&db.pool())
            .await
            .expect("the second one's PERSON");
    is_represented(db, second).await;
    answers(svc, &two, Some(&two.second))
        .await
        .expect("answered");
    two
}

/// The approval opens the record by the patient's number, and nobody is read back for the
/// answer again, before it or after it.
#[tokio::test]
async fn an_answer_for_a_represented_patient_opens_the_record_once_it_is_approved() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = answered_for_the_represented(&db, &svc).await;
    looks(&svc).await;
    assert_eq!(read_back(&db).await, 1, "one message for the answer");

    let one = shown(&svc).await;
    assert_eq!(one.ehr_ids, [two.ehr]);
    let decided = approve(&svc, &one).await.expect("the approval is stored");
    assert!(matches!(decided, Decided::Approved(_)), "{decided:?}");
    looks(&svc).await;

    let [first, second] = two.reached(&svc).await;
    assert!(!first.contains(&two.ehr), "not the first one's: {first:?}");
    assert!(
        second.contains(&two.ehr),
        "it opens for the second: {second:?}"
    );
    assert_eq!(waiting(&db).await, 0);
    assert_eq!(read_back(&db).await, 1, "and none after it");
}

/// While nobody approves it, the patient is not read back again and the record stays shut.
#[tokio::test]
async fn an_answer_that_waits_for_an_administrator_is_read_back_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = answered_for_the_represented(&db, &svc).await;
    for _ in 0..2 {
        looks(&svc).await;
        assert_eq!(read_back(&db).await, 1, "one message for the answer");
        assert_eq!(waiting(&db).await, 1, "one pseudonym waits");
        for opened in two.reached(&svc).await {
            assert!(!opened.contains(&two.ehr), "it stays shut: {opened:?}");
        }
    }
}

/// What a person has to do about the first record in doubt, as the list says it.
async fn to_do(svc: &FerroEhrService) -> serde_json::Value {
    let listed =
        serde_json::to_value(svc.pmir_refused().await.expect("the list")).expect("it writes");
    listed["records_in_doubt"][0]["to_do"].clone()
}

/// The list names the approval once the pseudonym waits for one, and the retry before it.
#[tokio::test]
async fn a_record_that_waits_for_an_approval_says_so() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    answered_for_the_represented(&db, &svc).await;
    assert_eq!(to_do(&svc).await, "answer-not-applied");
    looks(&svc).await;
    assert_eq!(waiting(&db).await, 1);
    assert_eq!(to_do(&svc).await, "waits-for-approval");
}

/// Nothing of an answer that was taken back is left to approve (#8879).
#[tokio::test]
async fn an_answer_taken_back_waits_for_no_approval() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = answered_for_the_represented(&db, &svc).await;
    looks(&svc).await;
    assert_eq!(waiting(&db).await, 1);
    withdraws(&svc, two.ehr).await.expect("taken back");
    assert_eq!(waiting(&db).await, 0, "from that moment on");
    assert_eq!(to_do(&svc).await, "open");
    looks(&svc).await;
    assert_eq!(waiting(&db).await, 0, "and after the patient is read back");
}

/// An approval that was given and not worked in yet, its answer taken back, while the Registry
/// states what `stated` says: it is refused, and nothing of it is written.
async fn approved_and_taken_back(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    stated: impl FnOnce(&Two) -> Vec<Notice>,
) -> Two {
    let two = answered_for_the_represented(db, svc).await;
    looks(svc).await;
    decided(&stated(&two));
    let one = shown(svc).await;
    let approval = match approve(svc, &one).await {
        Ok(Decided::Approved(approved)) => approved.message_id,
        other => panic!("it stands as it was shown: {other:?}"),
    };
    withdraws(svc, two.ehr).await.expect("taken back");
    let written = versions(db).await;
    assert_eq!(
        apply(svc).await,
        Some(Applied::Refused(approval, Refusal::ApprovalOutdated)),
        "the administrator finds it refused"
    );
    assert_eq!(versions(db).await, written, "no PERSON is written");
    assert_eq!(waiting(db).await, 0, "nothing is left to approve");
    assert_eq!(to_do(svc).await, "open", "the record is to be answered");
    two
}

/// An approval of an answer that was taken back opens nothing, then or later.
#[tokio::test]
async fn an_approval_of_an_answer_taken_back_opens_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = approved_and_taken_back(&db, &svc, |_| Vec::new()).await;
    looks(&svc).await;
    for reached in two.reached(&svc).await {
        assert!(!reached.contains(&two.ehr), "at neither: {reached:?}");
    }
    assert_eq!(waiting(&db).await, 0, "nothing is left to approve");
    assert_eq!(to_do(&svc).await, "open");
}

/// Nor does its pseudonym wait once more where the Registry states none for the patient.
#[tokio::test]
async fn an_approval_of_an_answer_taken_back_has_no_pseudonym_wait_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    approved_and_taken_back(&db, &svc, |two| vec![states(&two.second, &["NAT-B"], &[])]).await;
}
