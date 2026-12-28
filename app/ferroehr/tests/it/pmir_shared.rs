// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two patients of the Registry on one `PERSON`, as a release before the rule of one
//! patient could leave them: the operator's statement finds them, a start closes the
//! `PERSON` to every identifier, and it opens for its own patient alone once the other
//! one is unbound. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: the rules are our own design.

use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, identifier, patient, revise};
use crate::pmir_apart::{merges, opens, states, unknown};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::{list, retry, settle};
use crate::pmir_refusals::{apply, consumer, patient_with_ehr, receive, refused};
use crate::pmir_registry::{decided, registry};
use crate::policy_fixtures::create;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::demographic::identity_feed::shared::Look;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;

/// The `PERSON`s that identities of different patients are bound to, each with the
/// Registry's ids of those identities: the statement the book gives an operator.
const TWO_ON_ONE: &str = "WITH RECURSIVE line (person_id, bound, pix_id, merged_into) AS ( \
       SELECT person_id, pix_id, pix_id, merged_into \
         FROM party.pmir_identity WHERE person_id IS NOT NULL \
       UNION ALL \
       SELECT line.person_id, line.bound, i.pix_id, i.merged_into \
         FROM line JOIN party.pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT person_id, array_agg(bound ORDER BY bound) AS registry_ids \
       FROM line WHERE merged_into IS NULL \
      GROUP BY person_id HAVING count(DISTINCT pix_id) > 1";

/// What the operator's statement finds, which the server finds too.
async fn shared(db: &testkit::TestDb, svc: &FerroEhrService) -> Vec<(Uuid, Vec<String>)> {
    let mut found: Vec<(Uuid, Vec<String>)> = sqlx::query_as(TWO_ON_ONE)
        .fetch_all(&db.pool())
        .await
        .expect("the statement runs");
    found.sort();
    let persons: Vec<Uuid> = found.iter().map(|(person, _)| *person).collect();
    assert_eq!(
        svc.pmir_shared_persons().await.expect("they are found"),
        persons,
        "the server finds what the statement does"
    );
    found
}

/// Binds the identity `other` to the `PERSON` of `pix`, as an earlier release did.
async fn share(db: &testkit::TestDb, pix: &str, other: &str) {
    sqlx::query(
        "UPDATE party.pmir_identity SET person_id = \
         (SELECT person_id FROM party.pmir_identity WHERE pix_id = $2) WHERE pix_id = $1",
    )
    .bind(other)
    .bind(pix)
    .execute(&db.pool())
    .await
    .expect("the binding an earlier release made");
}

/// The operator unbinds the identity `other`.
async fn unbind(db: &testkit::TestDb, other: &str) {
    sqlx::query("UPDATE party.pmir_identity SET person_id = NULL WHERE pix_id = $1")
        .bind(other)
        .execute(&db.pool())
        .await
        .expect("the operator unbinds the other patient");
}

/// How many `PERSON`s a start of `svc` closes.
async fn start(svc: &FerroEhrService) -> usize {
    let registry = registry().await;
    svc.pmir_close_shared(&mut Look::default(), Instant::now(), &registry.subscription)
        .await
        .expect("the start closes them")
}

/// The patient B, whose `PERSON` carries the number of A too and is bound to both.
struct Pair {
    a: String,
    b: String,
    /// The record of B.
    ehr: EhrId,
}

async fn pair(db: &testkit::TestDb, svc: &FerroEhrService) -> Pair {
    let ehr = patient_with_ehr(svc, "B", &["NAT-A", "NAT-B"]).await;
    let (a, b) = (unknown(), unknown());
    let known = [states(&b, &["NAT-A", "NAT-B"]), states(&a, &[])];
    receive(svc, "known", &known).await;
    applied(svc).await;
    share(db, &b, &a).await;
    assert_eq!(opens(svc, "NAT-A").await, [ehr], "the wrong record is open");
    decided(&[states(&a, &["NAT-A"]), states(&b, &["NAT-B"])]);
    Pair { a, b, ehr }
}

/// What `NAT-A` and `NAT-B` open.
async fn both(svc: &FerroEhrService) -> [Vec<EhrId>; 2] {
    [opens(svc, "NAT-A").await, opens(svc, "NAT-B").await]
}

/// The id of the one refused message.
async fn listed(svc: &FerroEhrService) -> String {
    let messages = list(svc).await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    messages[0].message_id.clone()
}

/// Without a start in between, a message about either closes the record to every
/// identifier and is refused, until the one the `PERSON` is not of is unbound.
#[tokio::test]
async fn two_patients_on_one_person_are_found_and_refused_until_one_is_unbound() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B"]).await;
    let (a, b) = (unknown(), unknown());
    let known = [states(&b, &["NAT-B"]), states(&a, &["NAT-A"])];
    receive(&svc, "known", &known).await;
    applied(&svc).await;
    assert_eq!(shared(&db, &svc).await, Vec::new(), "each has their own");
    assert_eq!(start(&svc).await, 0, "there is nothing to close");

    share(&db, &b, &a).await;
    let mut ids = vec![a.clone(), b.clone()];
    ids.sort();
    let found = shared(&db, &svc).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, ids);

    for (id, notice) in [
        ("of-a", states(&a, &["NAT-A"])),
        ("of-b", states(&b, &["NAT-B"])),
    ] {
        receive(&svc, id, &[notice]).await;
        assert_eq!(apply(&svc).await, Some(refused(id, Refusal::Ambiguous)));
        assert_eq!(both(&svc).await, [vec![], vec![]], "{id}");
    }

    unbind(&db, &a).await;
    for id in ["of-b", "of-a"] {
        retry(&svc, id)
            .await
            .expect("the message goes back to the queue");
        applied(&svc).await;
    }
    assert_eq!(shared(&db, &svc).await, Vec::new());
    assert_eq!(both(&svc).await, [vec![], vec![ehr]]);
}

/// The start closes the `PERSON` to both numbers with one message an operator finds,
/// and a second start adds nothing.
#[tokio::test]
async fn a_start_closes_a_person_of_two_patients_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let Pair { a, b, .. } = pair(&db, &svc).await;
    for closes in [1, 0] {
        assert_eq!(start(&svc).await, closes);
        assert_eq!(both(&svc).await, [vec![], vec![]]);
        let messages = list(&svc).await;
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(messages[0].reason, Refusal::Ambiguous.code());
        let mut ids = vec![a.clone(), b.clone()];
        ids.sort();
        assert_eq!(messages[0].identities, ids);
        assert_eq!(messages[0].splits.len(), 1, "{messages:?}");
        assert_eq!(messages[0].splits[0].identifiers, 2);
    }
}

/// A replica of the earlier release beside this one claims only what is received, and
/// lifts only the splits of the message it works in: the closing gives it neither.
#[tokio::test]
async fn a_replica_beside_the_one_that_started_opens_nothing_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let beside = consumer(&db, false).await;
    let Pair { a, .. } = pair(&db, &svc).await;
    assert_eq!(start(&svc).await, 1);
    let closing = listed(&svc).await;
    assert_eq!(apply(&beside).await, None, "nothing waits to be applied");
    receive(&beside, "of-a", &[states(&a, &["NAT-A"])]).await;
    apply(&beside).await;
    // NOTE: our own design, the last step of every release's apply, whatever it changed before.
    sqlx::query("DELETE FROM party.pmir_suppression WHERE message_id = 'of-a'")
        .execute(&db.pool())
        .await
        .expect("the splits of its own message are lifted");
    assert_eq!(both(&beside).await, [vec![], vec![]]);
    let state: String =
        sqlx::query_scalar("SELECT state FROM party.pmir_message WHERE message_id = $1")
            .bind(&closing)
            .fetch_one(&db.pool())
            .await
            .expect("the message reads");
    assert_eq!(state, "refused");
}

/// A merge of the wrong one of the two into a third patient is refused, and what the
/// start closed stays closed.
#[tokio::test]
async fn a_merge_of_one_of_two_patients_on_one_person_opens_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let Pair { a, .. } = pair(&db, &svc).await;
    let of_c = patient_with_ehr(&svc, "C", &["NAT-C"]).await;
    let c = unknown();
    receive(&svc, "c", &[states(&c, &["NAT-C"])]).await;
    applied(&svc).await;
    start(&svc).await;
    let merge = [merges(&a, &c), states(&c, &["NAT-A", "NAT-C"])];
    receive(&svc, "merge", &merge).await;
    assert_eq!(both(&svc).await, [vec![], vec![]], "from receipt");
    assert_eq!(
        apply(&svc).await,
        Some(refused("merge", Refusal::Ambiguous))
    );
    assert_eq!(both(&svc).await, [vec![], vec![]]);
    assert_eq!(opens(&svc, "NAT-C").await, [of_c]);
}

/// Once the other patient is unbound, a retry reads the one who is left at the
/// Registry and opens the record to their number alone.
#[tokio::test]
async fn a_closed_person_opens_for_its_own_patient_after_a_retry() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let Pair { a, ehr, .. } = pair(&db, &svc).await;
    start(&svc).await;
    let closing = listed(&svc).await;
    retry(&svc, &closing).await.expect("the operator retries");
    assert_eq!(
        apply(&svc).await,
        Some(refused(&closing, Refusal::Ambiguous)),
        "both are still bound"
    );
    assert_eq!(both(&svc).await, [vec![], vec![]]);

    unbind(&db, &a).await;
    retry(&svc, &closing).await.expect("the operator retries");
    applied(&svc).await;
    assert_eq!(both(&svc).await, [vec![], vec![ehr]]);
    assert_eq!(start(&svc).await, 0);
}

/// A later message about its own patient has put the `PERSON` right, so the closing is
/// not retried: the operator settles it, and only the right number opens the record.
#[tokio::test]
async fn a_closing_a_later_message_superseded_is_settled() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let Pair { a, b, ehr } = pair(&db, &svc).await;
    start(&svc).await;
    let closing = listed(&svc).await;
    unbind(&db, &a).await;
    receive(&svc, "of-b", &[states(&b, &["NAT-B"])]).await;
    applied(&svc).await;
    assert_eq!(both(&svc).await, [vec![], vec![]], "it is still closed");
    let refusal = retry(&svc, &closing).await.expect_err("a superseded retry");
    assert!(matches!(refusal, ServiceError::Conflict(_)), "{refusal:?}");
    settle(&svc, &closing, Decision::LiftSplits, "B's numbers alone")
        .await
        .expect("the settlement commits");
    assert_eq!(both(&svc).await, [vec![], vec![ehr]]);
}

/// Splits lifted while both are still bound open the wrong record, until the next
/// start closes it again.
#[tokio::test]
async fn splits_lifted_too_early_are_made_again_by_the_next_start() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let Pair { ehr, .. } = pair(&db, &svc).await;
    start(&svc).await;
    let closing = listed(&svc).await;
    settle(&svc, &closing, Decision::LiftSplits, "too early")
        .await
        .expect("the settlement commits");
    assert_eq!(opens(&svc, "NAT-A").await, [ehr], "the wrong record");
    assert_eq!(start(&svc).await, 1);
    assert_eq!(both(&svc).await, [vec![], vec![]]);
}

/// A replica of the earlier release writes the other patient's number into a `PERSON`
/// that is closed to its own. No start follows: the same replica looks again after five
/// minutes and closes that number too.
#[tokio::test]
async fn a_number_written_after_the_start_is_closed_by_the_next_look() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let pseudonym = Uuid::now_v7().to_string();
    let with = |nat: &str| {
        patient(
            "B",
            &[identifier(NATIONAL, nat, "NI")],
            &[identifier(CLINICAL, &pseudonym, "PI")],
        )
    };
    let (person, uid) = create(&svc, PartyKind::Person, &with("NAT-B"))
        .await
        .expect("the patient commits");
    let ehr = create_ehr_subject(&svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;
    let (a, b) = (unknown(), unknown());
    let known = [states(&b, &["NAT-B"]), states(&a, &[])];
    receive(&svc, "known", &known).await;
    applied(&svc).await;
    share(&db, &b, &a).await;

    let registry = registry().await;
    let (mut look, started) = (Look::default(), Instant::now());
    let mut closes = async |after: u64| {
        let now = started + Duration::from_secs(after);
        svc.pmir_close_shared(&mut look, now, &registry.subscription)
            .await
            .expect("the replica looks")
    };
    assert_eq!(closes(0).await, 1);
    assert_eq!(both(&svc).await, [vec![], vec![]]);

    revise(&svc, person, &uid, &with("NAT-A")).await;
    assert_eq!(opens(&svc, "NAT-A").await, [ehr], "the wrong record");
    assert_eq!(closes(299).await, 0, "the next look is not due");
    assert_eq!(closes(300).await, 1);
    assert_eq!(both(&svc).await, [vec![], vec![]]);
    assert_eq!(closes(600).await, 0, "it is closed already");
}
