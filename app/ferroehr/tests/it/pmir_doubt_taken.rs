// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was decided on a record two patients can be of stays to be read, and a wrong answer
//! is taken back (#8847). No openEHR spec governs it: our own design.

use crate::pmir_doubt::{ASKED, Two};
use crate::pmir_doubt_answer::{answers, leaves_out};
use crate::pmir_doubt_back::takes_back;
use crate::pmir_doubt_record::{erases, restricted, restricts, writes};
use crate::pmir_doubt_sorted::{DECIDER, empties, moves, nobodys, own_record, told};
use crate::pmir_doubt_words::without_a_word;
use crate::pmir_no_holder::applied;
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::receive;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::ToDo;
use ferroehr::service::demographic::identity_feed::in_doubt::decision::{Decision, Taken};
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::versioning::committer::with_committer;

/// Takes back the answer about `ehr`.
pub(crate) async fn withdraws(
    svc: &FerroEhrService,
    ehr: EhrId,
) -> Result<SortedRecord, ServiceError> {
    let work = svc.withdraw_answer_in_doubt(ehr, ("A. Bakker, internist", "the wrong chart"));
    Box::pin(with_committer(Some(operator()), work)).await
}

/// Two patients apart and the record at neither, without a word of the Registry.
pub(crate) async fn apart_in_silence(svc: &FerroEhrService) -> Two {
    let two = without_a_word(svc).await;
    receive(svc, "left-out", &two.at_neither(None)).await;
    applied(svc).await;
    two
}

/// What was decided, the newest first.
fn kinds(record: &SortedRecord) -> Vec<Decision> {
    record.decisions.iter().map(|one| one.decision).collect()
}

/// The first of `record`'s decisions that is `decision`.
fn the(record: &SortedRecord, decision: Decision) -> &Taken {
    let mut all = record.decisions.iter();
    all.find(|one| one.decision == decision)
        .unwrap_or_else(|| panic!("{decision:?}: {record:?}"))
}

#[tokio::test]
async fn a_wrong_answer_is_taken_back_and_both_stay_to_be_read() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    let of_first = own_record(&svc, &two.of_first).await;
    let of_second = own_record(&svc, &two.of_second).await;
    answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered");
    leaves_out(&svc, &two, "the-next").await;
    let [first, _] = two.reached(&svc).await;
    assert!(first.contains(&two.ehr), "it opens for them: {first:?}");
    assert!(!told(&svc, of_second).await, "the doubt ended");

    let record = withdraws(&svc, two.ehr).await.expect("taken back");
    assert_eq!(record.to_do, Some(ToDo::Open));
    assert!(told(&svc, of_first).await && told(&svc, of_second).await);
    let refused = writes(&svc, two.ehr).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "it takes no new document at once: {refused:?}"
    );
    assert_eq!(kinds(&record), [Decision::Withdraw, Decision::Answer]);
    let answer = the(&record, Decision::Answer);
    assert_eq!(answer.patient.as_deref(), Some(two.first.as_str()));
    assert_eq!(answer.decided_by, DECIDER);
    assert_eq!(answer.reason, "from the paper chart");
    let withdrawn = the(&record, Decision::Withdraw);
    assert_eq!(withdrawn.decided_by, "A. Bakker, internist");
    assert_eq!(withdrawn.reason, "the wrong chart");
    for one in &record.decisions {
        assert!(one.operator.contains(&operator().subject), "{one:?}");
    }

    leaves_out(&svc, &two, "one-more").await;
    let [first, _] = two.reached(&svc).await;
    assert_eq!(first, [of_first], "their own record alone");
    let record = answers(&svc, &two, Some(&two.second))
        .await
        .expect("answered again");
    let again = [Decision::Answer, Decision::Withdraw, Decision::Answer];
    assert_eq!(kinds(&record), again);
}

/// The right answer does not wait until the wrong one is out of the first one's `PERSON`.
#[tokio::test]
async fn the_right_answer_follows_at_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered");
    leaves_out(&svc, &two, "the-next").await;
    withdraws(&svc, two.ehr).await.expect("taken back");
    let record = answers(&svc, &two, Some(&two.second))
        .await
        .expect("answered again");
    assert_eq!(record.to_do, Some(ToDo::AnswerNotApplied));

    let second = states(&two.second, &["NAT-B"], &[&two.of_second]);
    receive(&svc, "the-second", &[second]).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![], vec![two.ehr]]);
}

#[tokio::test]
async fn a_record_stays_restricted_when_the_answer_is_taken_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    let of_first = own_record(&svc, &two.of_first).await;
    restricts(&svc, of_first).await;
    answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered");
    leaves_out(&svc, &two, "the-next").await;
    assert!(restricted(&db.pool(), two.ehr).await, "it is theirs");
    withdraws(&svc, two.ehr).await.expect("taken back");
    assert!(restricted(&db.pool(), two.ehr).await, "it can be theirs");
}

#[tokio::test]
async fn nobody_can_tell_is_taken_back_after_the_record_was_emptied() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    let of_second = own_record(&svc, &two.of_second).await;
    answers(&svc, &two, None).await.expect("answered");
    empties(&svc, two.ehr).await.expect("nothing stands in it");
    assert!(!told(&svc, of_second).await, "the doubt ended");

    let record = withdraws(&svc, two.ehr).await.expect("taken back");
    assert_eq!(record.to_do, Some(ToDo::Open));
    assert!(told(&svc, of_second).await, "it is in doubt again");
    let all = [Decision::Withdraw, Decision::Empty, Decision::Nobody];
    assert_eq!(kinds(&record), all);
}

#[tokio::test]
async fn only_an_answer_given_here_is_taken_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    applied(&svc).await;
    let refused = withdraws(&svc, two.ehr).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    let work = svc.withdraw_answer_in_doubt(two.ehr, ("", "why"));
    let refused = Box::pin(with_committer(Some(operator()), work)).await;
    assert!(
        matches!(refused, Err(ServiceError::BadRequest(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_move_its_way_back_and_the_end_of_a_doubt_are_kept() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    empties(&svc, two.ehr).await.expect("it is empty");
    let record = takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let all = [Decision::Back, Decision::Empty, Decision::Move];
    assert_eq!(kinds(&record), all);
    let gone = the(&record, Decision::Move);
    assert_eq!(gone.object_id, Some(document.to_string()));
    assert_eq!(gone.other_ehr_id, Some(own));
    assert_eq!(gone.reason, "of the other patient");
    let back = the(&record, Decision::Back);
    let stands = record.documents.iter().find(|one| !one.deleted);
    let stands = stands.expect("it stands here").object_id;
    assert_eq!(back.object_id, Some(stands.to_string()));
    assert_eq!(back.reason, "it was the first patient's");
    for one in &record.decisions {
        assert_eq!(one.decided_by, DECIDER);
        assert!(one.operator.contains(&operator().subject), "{one:?}");
    }
}

#[tokio::test]
async fn a_decision_names_no_erased_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered");
    erases(&svc, &db.pool(), &two.of_first).await;
    let record = Box::pin(svc.record_in_doubt(two.ehr)).await.expect("read");
    let answer = the(&record, Decision::Answer);
    assert_eq!(answer.patient, None);
    assert_eq!(answer.reason, "");
    assert_eq!(answer.decided_by, DECIDER, "who decided stays");
}

#[tokio::test]
async fn a_move_names_no_erased_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    svc.admin_ehr_delete(own).await.expect("erased");
    let record = Box::pin(svc.record_in_doubt(two.ehr)).await.expect("read");
    let gone = the(&record, Decision::Move);
    assert_eq!(gone.other_ehr_id, None);
    assert_eq!(gone.reason, "");
    assert_eq!(gone.decided_by, DECIDER, "who decided stays");
}

/// A record that is erased leaves its decisions without a patient or a reason.
#[tokio::test]
async fn an_erased_record_leaves_no_reason() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_in_silence(&svc).await;
    answers(&svc, &two, None).await.expect("answered");
    svc.admin_ehr_delete(two.ehr).await.expect("erased");
    svc.settle_records_in_doubt().await.expect("the next look");
    let left: Vec<(String, Option<String>, String)> =
        sqlx::query_as("SELECT decided_by, patient, reason FROM party.pmir_question_decision")
            .fetch_all(&db.pool())
            .await
            .expect("the decisions");
    assert_eq!(left, [(DECIDER.to_owned(), None, String::new())]);
}
