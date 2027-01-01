// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One number the Registry states for two patients at once. `FerroPIX` does so after a
//! steward takes a record out of a person when both records carry the number of an
//! authoritative domain (#8857). The number stays with the patient who has it here, whose
//! record it opens as before, and what else the message says of each holds. It goes to the
//! other one once the Registry states it for them alone. PMIR 1.6.0 §2:3.93.4.1.3
//! leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use stub_server::MockServer;
use uuid::Uuid;

use crate::access_path_metrics::{recorder, sample};
use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{create_ehr_subject, record_notices, status_naming};
use crate::outbox_feed::statements_like;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::{merges, unknown};
use crate::pmir_doubt::{ASKED, Two, in_question};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, declared, states};
use crate::pmir_refusals::{apply, patient_with_ehr, receive, refused, trc};
use crate::pmir_registry::registry;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::number::NumberOfTwo;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::telemetry::metrics::PMIR_NUMBERS_OF_TWO;

/// The numbers of two patients an operator sees.
async fn listed(svc: &FerroEhrService) -> Vec<NumberOfTwo> {
    svc.pmir_refused().await.expect("the list").numbers_of_two
}

/// The patients of each of them: whose record it opens, and who else has it.
pub(crate) async fn both(svc: &FerroEhrService) -> Vec<(Option<String>, Vec<String>)> {
    let listed = listed(svc).await.into_iter();
    listed
        .map(|number| (number.opens_for, number.also_stated_for))
        .collect()
}

/// How many patients the applier finds left alone with a number between two messages.
pub(crate) async fn left(svc: &FerroEhrService) -> usize {
    let registry = registry().await;
    Box::pin(svc.pmir_give_numbers(&registry.subscription))
        .await
        .expect("the Registry answers")
}

/// The one patient who is left with a number gets it.
pub(crate) async fn given(svc: &FerroEhrService) {
    assert_eq!(left(svc).await, 1, "one is left");
    applied(svc).await;
}

/// A steward takes the second patient out and nobody knows whose the pseudonym is. Both
/// still carry NAT-N.
#[tokio::test]
async fn a_pseudonym_in_question_is_closed_beside_a_number_of_both() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let one = states(&two.first, &["NAT-A", "NAT-B", "NAT-N"], &[&two.doubtful]);
    receive(&svc, "one-number", &[one]).await;
    applied(&svc).await;

    let apart = [
        states(&two.first, &["NAT-A", "NAT-N"], &[&two.of_first]),
        states(&two.second, &["NAT-B", "NAT-N"], &[&two.of_second]),
    ]
    .map(|notice| in_question(notice, &two.doubtful, ("open", ASKED)));
    receive(&svc, "aside", &apart).await;
    applied(&svc).await;

    assert_eq!(two.reached(&svc).await, [vec![], vec![]], "at neither");
    let record = record_notices(&svc, two.ehr).await;
    assert!(record.in_doubt_since.is_some(), "the record in doubt");
    for pseudonym in [&two.of_first, &two.of_second] {
        let subject =
            ferroehr::storage::access_projection::EhrSubject::new(CLINICAL, pseudonym.as_str());
        let since = svc.doubt_without_a_record(&subject).await.expect("read");
        assert!(since.is_some(), "whoever finds no record is told");
    }
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, Vec::<EhrId>::new());
    assert_eq!(both(&svc).await, [(Some(two.first), vec![two.second])]);
}

/// Two patients with a record each, whom the Registry states NAT-N for, and no pseudonym
/// in question.
pub(crate) struct Shared {
    /// The Registry's id, the pseudonym and the record of the one who had it first.
    pub(crate) first: (String, String, EhrId),
    /// And of the other one.
    pub(crate) second: (String, String, EhrId),
}

impl Shared {
    pub(crate) async fn new(svc: &FerroEhrService) -> Self {
        let [of_a, of_b] = [unknown(), unknown()];
        let first = create_ehr_subject(svc, &SubjectRef::person(&of_a, CLINICAL)).await;
        let second = create_ehr_subject(svc, &SubjectRef::person(&of_b, CLINICAL)).await;
        Self {
            first: (unknown(), of_a, first),
            second: (unknown(), of_b, second),
        }
    }

    /// The first one with `numbers`.
    pub(crate) fn first(&self, numbers: &[&str]) -> [Notice; 1] {
        [states(&self.first.0, numbers, &[&self.first.1])]
    }

    /// The second one with `numbers`.
    pub(crate) fn second(&self, numbers: &[&str]) -> [Notice; 1] {
        [states(&self.second.0, numbers, &[&self.second.1])]
    }

    /// The first one has NAT-N, and the Registry states it for the second one as well.
    async fn stated(svc: &FerroEhrService) -> Self {
        let two = Self::new(svc).await;
        receive(svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
        applied(svc).await;
        receive(svc, "second", &two.second(&["NAT-B", "NAT-N"])).await;
        applied(svc).await;
        two
    }

    /// The records NAT-A, NAT-B and NAT-N open are those of `first`, `second` and `n`.
    async fn assert_opens(&self, svc: &FerroEhrService, n: &[EhrId]) {
        let own = [("NAT-A", [self.first.2]), ("NAT-B", [self.second.2])];
        for (number, ehr) in own {
            assert_eq!(trc(svc, NATIONAL, number).await, ehr, "{number}");
        }
        assert_eq!(trc(svc, NATIONAL, "NAT-N").await, n, "the number of both");
    }
}

/// Whether whoever reads `ehr` is told that it can hold another patient's documents.
pub(crate) async fn told(svc: &FerroEhrService, ehr: EhrId) -> bool {
    record_notices(svc, ehr).await.in_doubt_since.is_some()
}

#[tokio::test]
async fn a_number_of_two_patients_stays_with_the_one_who_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    two.assert_opens(&svc, &[two.first.2]).await;
    assert!(told(&svc, two.first.2).await, "it can be the other one's");
    assert!(
        told(&svc, two.second.2).await,
        "their documents can be there"
    );
    let listed = listed(&svc).await;
    let [number] = listed.as_slice() else {
        panic!("one number: {listed:?}")
    };
    assert_eq!(number.domain, NATIONAL);
    assert_eq!(number.opens_for.as_ref(), Some(&two.first.0));
    assert_eq!(number.also_stated_for, std::slice::from_ref(&two.second.0));
    assert_eq!(number.ehr_ids, [two.first.2]);
    assert_eq!(number.by_number_alone, "refused", "what a partner gets");
    let wire = serde_json::to_string(&listed).expect("the list writes");
    assert!(!wire.contains("NAT-N"), "no number in it: {wire}");
    assert_eq!(left(&svc).await, 0, "nobody is left with it yet");
}

/// The other patient's own number is taken off them by the message that states NAT-N.
#[tokio::test]
async fn a_patient_who_loses_their_own_number_does_not_get_the_one_of_another() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    receive(&svc, "own", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-N"])).await;
    applied(&svc).await;
    for number in ["NAT-A", "NAT-N"] {
        assert_eq!(trc(&svc, NATIONAL, number).await, [two.first.2], "{number}");
    }
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, Vec::<EhrId>::new());
    assert_eq!(both(&svc).await, [(Some(two.first.0), vec![two.second.0])]);
}

#[tokio::test]
async fn a_number_goes_to_the_other_patient_once_the_first_loses_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    receive(&svc, "decided", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    two.assert_opens(&svc, &[]).await;
    given(&svc).await;
    two.assert_opens(&svc, &[two.second.2]).await;
    assert_eq!(both(&svc).await, []);
    for ehr in [two.first.2, two.second.2] {
        assert!(!told(&svc, ehr).await, "one patient has it now");
    }
}

#[tokio::test]
async fn a_number_stays_once_the_other_patient_loses_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    receive(&svc, "decided", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    two.assert_opens(&svc, &[two.first.2]).await;
    assert_eq!(both(&svc).await, []);
    assert!(!told(&svc, two.first.2).await, "one patient has it now");
    assert_eq!(left(&svc).await, 0);
}

/// The gauge the shipped alert reads counts the number until one patient has it.
#[tokio::test]
async fn the_gauge_counts_a_number_while_two_patients_have_it() {
    let telemetry = recorder();
    let counted = || {
        let rendered = telemetry.render_prometheus().expect("the metrics render");
        sample(&rendered, PMIR_NUMBERS_OF_TWO)
    };
    let alerts = include_str!("../../../../docker/observability/alerts.yml");
    let rule = format!("expr: max({PMIR_NUMBERS_OF_TWO}) > 0");
    assert!(alerts.contains(&rule), "the alert reads the gauge");

    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    assert_eq!(counted(), 1, "two patients have it");
    receive(&svc, "decided", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    assert_eq!(counted(), 0, "one patient has it");
}

/// The first message states it for both, and neither had it: nothing says whose it is.
#[tokio::test]
async fn a_new_number_of_two_patients_opens_nobodys_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let [first] = two.first(&["NAT-A", "NAT-N"]);
    let [second] = two.second(&["NAT-B", "NAT-N"]);
    receive(&svc, "both", &[first, second]).await;
    applied(&svc).await;
    two.assert_opens(&svc, &[]).await;
    let mut patients = vec![two.first.0.clone(), two.second.0.clone()];
    patients.sort();
    assert_eq!(both(&svc).await, [(None, patients)]);
    assert_eq!(left(&svc).await, 0, "two are left");

    receive(&svc, "decided", &two.second(&["NAT-B"])).await;
    applied(&svc).await;
    given(&svc).await;
    two.assert_opens(&svc, &[two.first.2]).await;
    assert_eq!(both(&svc).await, []);
}

/// Neither patient's own reference makes a second EHR, and the number itself makes none.
#[tokio::test]
async fn a_number_of_two_patients_makes_no_second_ehr() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    let subject =
        |id: &str, namespace: &str| WriteRequest::new(Some(status_naming(id, namespace, "PERSON")));
    for pseudonym in [&two.first.1, &two.second.1] {
        let refusal = Box::pin(svc.create_ehr_meta(subject(pseudonym, CLINICAL)))
            .await
            .expect_err("they have a record");
        assert!(matches!(refusal, ServiceError::Conflict(_)), "{refusal:?}");
    }
    Box::pin(svc.create_ehr_meta(subject("NAT-N", NATIONAL)))
        .await
        .expect_err("a number names no record");
    let ehrs: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.ehr")
        .fetch_one(&db.pool())
        .await
        .expect("the records count");
    assert_eq!(ehrs, 2);
}

/// A number on a `PERSON` nobody announced: the message waits for an operator, and what it
/// says of a pseudonym and the new pseudonyms hold.
#[tokio::test]
async fn a_number_on_a_person_of_nobody_keeps_no_pseudonym_from_its_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    patient_with_ehr(&svc, "C", &["NAT-N", "NAT-C"]).await;
    let person = async || -> Vec<(Uuid, String)> {
        sqlx::query_as(
            "SELECT holder_id, value FROM party.binding_patient_identifier \
             WHERE value IN ('NAT-N', 'NAT-C') ORDER BY value",
        )
        .fetch_all(&db.pool())
        .await
        .expect("the identifiers read")
    };
    let before = person().await;
    let apart = [
        states(&two.first, &["NAT-A", "NAT-N"], &[&two.of_first]),
        states(&two.second, &["NAT-B"], &[&two.of_second]),
    ]
    .map(|notice| in_question(notice, &two.doubtful, ("open", ASKED)));
    receive(&svc, "aside", &apart).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("aside", Refusal::Contested))
    );
    assert_eq!(two.reached(&svc).await, [vec![], vec![]], "at neither");
    let theirs = declared(&db).await;
    for pseudonym in [&two.of_first, &two.of_second] {
        assert!(theirs.contains(&vec![pseudonym.clone()]), "{theirs:?}");
    }
    assert_eq!(person().await, before, "the PERSON stays as it is");
    assert_eq!(both(&svc).await, [], "it is a refused message");
}

/// The message `id` as an earlier release refused it, whole.
async fn refused_before(db: &testkit::TestDb, id: &str) {
    sqlx::query(
        "UPDATE party.pmir_message SET state = 'refused', reason = 'contested', \
         refused_at = now(), attempts = 1 WHERE message_id = $1",
    )
    .bind(id)
    .execute(&db.pool())
    .await
    .expect("the store as it was");
}

/// Runs the statement of the upgrade that puts such messages back.
async fn upgrade(db: &testkit::TestDb) {
    let migration = include_str!("../../migrations/party/0048_number_of_two.sql");
    let (_, rest) = migration
        .split_once("UPDATE pmir_message")
        .expect("the retry");
    let (retry, _) = rest.split_once(";\n").expect("its end");
    let retry = retry.replace("pmir_message", "party.pmir_message");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE party.pmir_message{retry}"
    )))
    .execute(&db.pool())
    .await
    .expect("the upgrade");
}

/// A message an earlier release refused whole is applied by itself after the upgrade.
#[tokio::test]
async fn a_message_refused_before_the_upgrade_is_applied_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B", "NAT-N"])).await;
    refused_before(&db, "second").await;
    upgrade(&db).await;
    applied(&svc).await;
    two.assert_opens(&svc, &[two.first.2]).await;
    assert_eq!(
        both(&svc).await,
        [(Some(two.first.0.clone()), vec![two.second.0.clone()])]
    );
}

/// An earlier release refused it, and the Registry stated the first patient again since.
/// The Registry does not answer after the upgrade: the number they got stays theirs.
#[tokio::test]
async fn the_upgrade_splits_no_number_the_patient_got_since() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    let [first] = two.first(&["NAT-A", "NAT-N"]);
    let [second] = two.second(&["NAT-B", "NAT-N"]);
    receive(&svc, "second", &[first, second]).await;
    refused_before(&db, "second").await;
    receive(&svc, "since", &two.first(&["NAT-A", "NAT-N", "NAT-C"])).await;
    applied(&svc).await;
    upgrade(&db).await;

    let silent = MockServer::start().await;
    let silent = crate::pmir_subscription::subscription(&silent);
    let turn = Box::pin(svc.pmir_apply_next(Uuid::now_v7(), &silent)).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-C").await, [two.first.2]);
    assert_eq!(turn.expect("nothing to apply"), None, "it is overtaken");
}

/// A patient without a `PERSON` here, whom the Registry states `numbers` for.
pub(crate) fn unrecorded(pix: &str, numbers: &[&str]) -> Notice {
    states(pix, numbers, &[])
}

/// One message states a new number for a patient with a record and for one without any:
/// the record it opens says so.
async fn new_number_beside_nobody(unrecorded_first: bool) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let other = unknown();
    let [first] = two.first(&["NAT-A", "NAT-N"]);
    let mut both_of_them = [first, unrecorded(&other, &["NAT-B", "NAT-N"])];
    if unrecorded_first {
        both_of_them.reverse();
    }
    receive(&svc, "both", &both_of_them).await;
    applied(&svc).await;
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-N").await,
        [two.first.2],
        "the one with a record"
    );
    assert!(told(&svc, two.first.2).await, "it can be the other one's");
    assert_eq!(
        both(&svc).await,
        [(Some(two.first.0), vec![other])],
        "both are listed"
    );
}

#[tokio::test]
async fn a_new_number_shared_with_a_patient_without_a_person_is_told() {
    new_number_beside_nobody(false).await;
}

#[tokio::test]
async fn a_new_number_shared_with_a_patient_without_a_person_named_first_is_told() {
    new_number_beside_nobody(true).await;
}

/// The number passes from its first patient to the second one with a record, while the
/// Registry goes on stating it for a third one without any.
#[tokio::test]
async fn a_patient_without_a_person_waits_on_beside_the_one_who_gets_the_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    let third = unknown();
    receive(&svc, "third", &[unrecorded(&third, &["NAT-N"])]).await;
    applied(&svc).await;
    receive(&svc, "decided", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    given(&svc).await;
    two.assert_opens(&svc, &[two.second.2]).await;
    assert!(told(&svc, two.second.2).await, "it can be the third one's");
    assert_eq!(both(&svc).await, [(Some(two.second.0), vec![third])]);
}

/// Nobody with a record has the number any more, so nobody has to act; the next patient
/// who gets it shares it with the one the Registry stated it for all along.
#[tokio::test]
async fn a_patient_without_a_person_is_listed_once_another_one_has_the_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let other = unknown();
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    receive(&svc, "other", &[unrecorded(&other, &["NAT-N"])]).await;
    applied(&svc).await;
    receive(&svc, "decided", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    assert_eq!(left(&svc).await, 0, "they have no record it could open");
    assert_eq!(both(&svc).await, [], "one patient has it");

    receive(&svc, "second", &two.second(&["NAT-B", "NAT-N"])).await;
    applied(&svc).await;
    two.assert_opens(&svc, &[two.second.2]).await;
    assert!(told(&svc, two.second.2).await, "it can be the other one's");
    assert_eq!(both(&svc).await, [(Some(two.second.0), vec![other])]);
}

/// The patient who has the number is merged into one with a record of their own while
/// another one waits for it: the survivor is the same patient and keeps it.
async fn merged_while_another_waits(names_the_other: bool) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::stated(&svc).await;
    let of_survivor = unknown();
    let own = create_ehr_subject(&svc, &SubjectRef::person(&of_survivor, CLINICAL)).await;
    let survivor = unknown();
    receive(
        &svc,
        "survivor",
        &[states(&survivor, &["NAT-S"], &[&of_survivor])],
    )
    .await;
    applied(&svc).await;

    let mut merge = vec![
        merges(&two.first.0, &survivor),
        states(&survivor, &["NAT-A", "NAT-S", "NAT-N"], &[]),
    ];
    if names_the_other {
        let [second] = two.second(&["NAT-B", "NAT-N"]);
        merge.insert(0, second);
    }
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    let mut records = vec![two.first.2, own];
    records.sort();
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-N").await,
        records,
        "the survivor keeps it"
    );
    for ehr in records {
        assert!(told(&svc, ehr).await, "it can be the other one's");
    }
    assert_eq!(
        both(&svc).await,
        [(Some(survivor), vec![two.second.0])],
        "both are listed"
    );
}

#[tokio::test]
async fn a_number_of_two_patients_stays_with_the_survivor_of_a_merge() {
    merged_while_another_waits(false).await;
}

/// The message states the number for the other patient before it names the merge.
#[tokio::test]
async fn a_number_stays_with_the_survivor_when_the_merge_names_the_other_patient() {
    merged_while_another_waits(true).await;
}

/// What is told of the records is read once, however many numbers two patients share.
#[tokio::test]
async fn the_records_of_many_shared_numbers_are_read_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-N", "NAT-O", "NAT-P"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-N", "NAT-O", "NAT-P"])).await;
    applied(&svc).await;
    assert_eq!(both(&svc).await.len(), 3);

    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the statement counts reset");
    svc.settle_records_in_doubt().await.expect("the look");
    let read = statements_like(&pool, "%AS s(namespace, id)%").await;
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
    assert_eq!(read, 1, "the records of every number in one read");
}
