// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What others do with a number the Registry states for a patient (#8863): a caller who
//! creates an EHR under it reads the same answer whether or not somebody has it, an operator
//! closes a message that was applied in part, and a number comes on a `PERSON` the feed has
//! not tied. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities:
//! our own design.

use crate::fixtures::status_naming;
use crate::patient_index::NATIONAL;
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, both, told};
use crate::pmir_operator::{list, settle};
use crate::pmir_person::consumer;
use crate::pmir_refusals::{apply, patient_with_ehr, receive, refused, trc};
use crate::policy_fixtures::granting;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::version_update::WriteRequest;

/// No record.
const NOBODY: Vec<EhrId> = Vec::new();

/// What `POST /ehr` comes to with `number` as the subject.
async fn created(svc: &FerroEhrService, number: &str) -> Result<EhrId, ServiceError> {
    let status = status_naming(number, NATIONAL, "PERSON");
    Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status))))
        .await
        .map(|(ehr, _)| ehr)
}

/// The paths and the messages `POST /ehr` is refused with for `number`.
async fn refusal(svc: &FerroEhrService, number: &str) -> Vec<(String, String)> {
    match created(svc, number).await {
        Err(ServiceError::ValidationFailed(findings)) => findings
            .into_iter()
            .map(|finding| (finding.path, finding.message))
            .collect(),
        other => panic!("{number}: a validation refusal, not {other:?}"),
    }
}

/// Where the clinical side takes pseudonyms only, the refusal names the two places that
/// hold no pseudonym, and reads the same for a number of two patients, of one, of one who
/// waits for it and of nobody.
#[tokio::test]
async fn a_record_under_a_number_is_refused_the_same_whoever_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of_nobody = refusal(&svc, "NAT-N").await;
    let paths: Vec<&str> = of_nobody.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths.len(), 2, "{of_nobody:?}");
    assert!(
        paths[0].ends_with("subject/external_ref/namespace"),
        "{paths:?}"
    );
    assert!(
        paths[1].ends_with("subject/external_ref/id/value"),
        "{paths:?}"
    );
    for (_, message) in &of_nobody {
        assert!(!message.contains("NAT-N"), "{message}");
    }

    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    assert_eq!(refusal(&svc, "NAT-N").await, of_nobody, "one has it");
    receive(&svc, "second", &two.second(&["NAT-B", "NAT-N"])).await;
    applied(&svc).await;
    assert_eq!(both(&svc).await.len(), 1, "a number of two");
    assert_eq!(refusal(&svc, "NAT-N").await, of_nobody, "two have it");
    assert_eq!(refusal(&svc, "NAT-Z").await, of_nobody, "nobody has it");
    receive(&svc, "decided", &two.first(&["NAT-A"])).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, NOBODY);
    assert_eq!(refusal(&svc, "NAT-N").await, of_nobody, "one waits for it");
}

/// Where the clinical side takes any subject, a record is made under each number alike. A
/// second one is refused for the record made before, whoever has the number (ITS-REST EHR
/// API, `409_EHR`).
#[tokio::test]
async fn a_record_under_a_number_is_made_the_same_where_any_subject_is_taken() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    receive(&svc, "second", &two.second(&["NAT-B", "NAT-N"])).await;
    applied(&svc).await;

    let domains = ferroehr::db::domain::DomainPools::from_shared(&db.pool());
    let open = granting(FerroEhrService::new(&domains)).await;
    for number in ["NAT-N", "NAT-A", "NAT-Z"] {
        created(&open, number)
            .await
            .unwrap_or_else(|refusal| panic!("{number}: {refusal:?}"));
        let again = created(&open, number).await;
        assert!(
            matches!(again, Err(ServiceError::Conflict(_))),
            "{number}: {again:?}"
        );
    }
}

/// The first patient gets NAT-D and NAT-N in a message, and a `PERSON` nobody announced
/// has NAT-N beside NAT-C: the message is refused for it and holds for NAT-D. The record of
/// the first patient and the one under NAT-C.
async fn applied_in_part(svc: &FerroEhrService) -> [EhrId; 2] {
    let two = Shared::new(svc).await;
    receive(svc, "known", &two.first(&["NAT-A"])).await;
    applied(svc).await;
    let other = patient_with_ehr(svc, "C", &["NAT-C", "NAT-N"]).await;
    receive(svc, "aside", &two.first(&["NAT-A", "NAT-D", "NAT-N"])).await;
    let turn = apply(svc).await;
    assert_eq!(
        turn,
        Some(refused("aside", Refusal::Contested)),
        "a PERSON of nobody has the number"
    );
    let of_first = two.first.2;
    opens(svc, [&[of_first], &[other], &[]]).await;
    [of_first, other]
}

/// The records NAT-D, NAT-C and NAT-N open are `records`.
async fn opens(svc: &FerroEhrService, records: [&[EhrId]; 3]) {
    for (number, records) in ["NAT-D", "NAT-C", "NAT-N"].into_iter().zip(records) {
        assert_eq!(trc(svc, NATIONAL, number).await, records, "{number}");
    }
}

/// A discard takes nothing back of what holds, and the number opens nobody's record still.
#[tokio::test]
async fn a_discard_of_a_message_applied_in_part_keeps_what_holds() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let [of_first, other] = applied_in_part(&svc).await;
    let lifted = settle(&svc, "aside", Decision::Discard, "C has the number").await;
    assert_eq!(lifted.expect("the discard commits"), 0);
    assert_eq!(list(&svc).await, [], "no message is left to settle");
    opens(&svc, [&[of_first], &[other], &[]]).await;
}

/// A lift opens the record of the one whose `PERSON` has the number, and takes nothing back
/// of what holds.
#[tokio::test]
async fn a_lift_of_a_message_applied_in_part_opens_the_number_where_it_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let [of_first, other] = applied_in_part(&svc).await;
    let lifted = settle(&svc, "aside", Decision::LiftSplits, "C has the number").await;
    assert_eq!(lifted.expect("the lift commits"), 1);
    assert_eq!(list(&svc).await, [], "no message is left to settle");
    opens(&svc, [&[of_first], &[other], &[other]]).await;
}

/// Two patients wait for a number neither has, and an operator writes it on a `PERSON` the
/// feed has not tied: it opens that record, the list names both who wait, and whoever reads
/// one of the three records is told.
#[tokio::test]
async fn a_number_on_an_untied_person_is_listed_and_told_while_two_wait() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Shared::new(&svc).await;
    let [first] = two.first(&["NAT-A", "NAT-N"]);
    let [second] = two.second(&["NAT-B", "NAT-N"]);
    receive(&svc, "both", &[first, second]).await;
    applied(&svc).await;
    for ehr in [two.first.2, two.second.2] {
        assert!(!told(&svc, ehr).await, "the number opens no record");
    }

    let other = patient_with_ehr(&svc, "C", &["NAT-N"]).await;
    svc.settle_records_in_doubt().await.expect("the next look");
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [other]);
    let mut waiting = vec![two.first.0.clone(), two.second.0.clone()];
    waiting.sort();
    let listed = svc.pmir_refused().await.expect("the list").numbers_of_two;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].opens_for, None, "the Registry named nobody there");
    assert_eq!(listed[0].ehr_ids, [other]);
    assert_eq!(listed[0].also_stated_for, waiting);
    for ehr in [other, two.first.2, two.second.2] {
        assert!(told(&svc, ehr).await, "{ehr}");
    }
}
