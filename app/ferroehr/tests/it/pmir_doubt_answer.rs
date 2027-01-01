// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person answers whose a record is when the Registry left its pseudonym out without a word
//! and never says more (#8847). No openEHR spec governs it: our own design.

use crate::operator_acts::{drained, recording};
use crate::pmir_doubt::{ASKED, Two};
use crate::pmir_doubt_record::writes;
use crate::pmir_doubt_sorted::{DECIDER, document, moves, object, own_record, told};
use crate::pmir_doubt_words::without_a_word;
use crate::pmir_no_holder::applied;
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::receive;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::ToDo;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::versioning::committer::with_committer;

/// Answers that the record of `two` is of the patient `holder`, or of nobody.
pub(crate) async fn answers(
    svc: &FerroEhrService,
    two: &Two,
    holder: Option<&str>,
) -> Result<SortedRecord, ServiceError> {
    let work = svc.answer_record_in_doubt(two.ehr, holder, (DECIDER, "from the paper chart"));
    Box::pin(with_committer(Some(operator()), work)).await
}

/// The first patient's own message, which leaves the doubtful pseudonym out, as `id`.
pub(crate) async fn leaves_out(svc: &FerroEhrService, two: &Two, id: &str) {
    let first = states(&two.first, &["NAT-A"], &[&two.of_first]);
    receive(svc, id, &[first]).await;
    applied(svc).await;
}

/// Two patients apart, and the record at neither since a message without a word.
async fn in_silence(svc: &FerroEhrService) -> Two {
    let two = without_a_word(svc).await;
    leaves_out(svc, &two, "left-out").await;
    let refused = writes(svc, two.ehr).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "it opens for nobody: {refused:?}"
    );
    two
}

#[tokio::test]
async fn an_operator_answers_whose_the_record_is_and_later_messages_keep_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = in_silence(&svc).await;
    let record = answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered");
    assert_eq!(record.to_do, Some(ToDo::AnswerNotApplied));

    for id in ["the-next", "one-more"] {
        leaves_out(&svc, &two, id).await;
        assert_eq!(two.reached(&svc).await[0], [two.ehr], "{id}");
        writes(&svc, two.ehr).await.expect("it takes new documents");
    }
}

#[tokio::test]
async fn an_operator_says_that_nobody_can_tell() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = without_a_word(&svc).await;
    let document = object(&document(&svc, two.ehr).await);
    receive(&svc, "left-out", &two.at_neither(None)).await;
    applied(&svc).await;
    let record = answers(&svc, &two, None).await.expect("answered");
    assert_eq!(record.to_do, Some(ToDo::NobodyCanTell));

    let own = own_record(&svc, &two.of_second).await;
    assert!(told(&svc, own).await, "one of theirs can stand there");
    leaves_out(&svc, &two, "the-next").await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("its documents can be moved");
    assert_eq!(record.to_do, Some(ToDo::NobodyCanTell), "the answer stays");
}

#[tokio::test]
async fn the_word_of_the_registry_is_taken_over_an_operators_answer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = in_silence(&svc).await;
    answers(&svc, &two, None).await.expect("answered");

    let second = states(&two.second, &["NAT-B"], &[&two.doubtful]);
    receive(&svc, "announced", &[second]).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await[1], [two.ehr], "it is the second's");
    writes(&svc, two.ehr).await.expect("it takes new documents");
}

#[tokio::test]
async fn a_question_the_registry_asked_is_answered_there() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    applied(&svc).await;
    let refused = answers(&svc, &two, Some(&two.first)).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn an_answer_names_one_of_the_patients() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = in_silence(&svc).await;
    let refused = answers(&svc, &two, Some("somebody else")).await;
    assert!(
        matches!(refused, Err(ServiceError::BadRequest(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn an_answer_is_in_the_access_log_of_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, handle) = recording(consumer(&db).await, &pool).await;
    let two = in_silence(&svc).await;
    answers(&svc, &two, None).await.expect("answered");
    drained(svc, handle).await;
    let named: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_trail \
          WHERE ehr_id = $1 AND action = 'U' AND resource_id LIKE 'record-in-doubt:%'",
    )
    .bind(two.ehr.0.to_string())
    .fetch_one(&pool)
    .await
    .expect("the access trail reads");
    assert_eq!(named, 1, "the answer, once");
}
