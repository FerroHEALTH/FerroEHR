// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `PERSON` the feed has tied to nobody, found by one identifier of a patient while it
//! carries another one: the Registry is asked whose that is (ITI-78, PDQm 3.2.0
//! §2:3.78.4.1), and its answer says whether the `PERSON` is theirs. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: the rules are our
//! own design.

use std::time::Duration;

use fhir_types::r4::patient::Patient;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use uuid::Uuid;
use wiremock::ResponseTemplate;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_apart::{merges, opens, states, unknown};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::retry;
use crate::pmir_refusals::{
    OTHER, apply, consumer, fhir_patient, merged, national, patient_with_ehr, receive, refused, trc,
};
use crate::pmir_registry::{apply_next, decided, registry, searched, searches};
use crate::pmir_subscription::subscription_within;
use crate::policy_fixtures::create;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;

const NOBODY: Vec<EhrId> = Vec::new();

/// The record of a patient nobody announced, whose `PERSON` carries the national
/// identifiers `nationals` and those of a hospital, `locals`.
async fn unannounced(
    svc: &FerroEhrService,
    name: &str,
    nationals: &[&str],
    locals: &[&str],
) -> EhrId {
    let pseudonym = Uuid::now_v7().to_string();
    let identifiers: Vec<_> = nationals
        .iter()
        .map(|value| identifier(NATIONAL, value, "NI"))
        .chain(locals.iter().map(|value| identifier(OTHER, value, "MR")))
        .collect();
    let body = patient(
        name,
        &identifiers,
        &[identifier(CLINICAL, &pseudonym, "PI")],
    );
    create(svc, PartyKind::Person, &body)
        .await
        .expect("the patient commits");
    create_ehr_subject(svc, &SubjectRef::person(&pseudonym, CLINICAL)).await
}

/// The merge of `gone`, who still has the national identifier `nat`, into `survivor`.
fn merges_with(gone: &str, nat: &str, survivor: &str) -> Notice {
    Notice::Merged(Box::new(Patient {
        identifier: national(gone, &[nat]).identifier,
        ..merged(gone, survivor)
    }))
}

/// The number that moved is A's, and the hospital's own on the same `PERSON` is B's,
/// whom the message leaves out: the `PERSON` is closed to both.
#[tokio::test]
async fn a_person_with_a_number_of_another_patient_is_not_taken() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "B", &["NAT-X"], &["MRN-B"]).await;
    assert_eq!(opens(&svc, "NAT-X").await, [ehr]);
    let of_b = fhir_patient(&unknown(), &[(OTHER, "MRN-B")]);
    decided(&[Notice::Updated(Box::new(of_b))]);
    receive(&svc, "moved", &[states(&unknown(), &["NAT-X"])]).await;
    assert_eq!(opens(&svc, "NAT-X").await, NOBODY, "from receipt");
    assert_eq!(
        apply(&svc).await,
        Some(refused("moved", Refusal::Ambiguous))
    );
    assert_eq!(opens(&svc, "NAT-X").await, NOBODY);
    assert_eq!(trc(&svc, OTHER, "MRN-B").await, NOBODY);
}

/// Nobody at the Registry has the old numbers: the `PERSON` is the patient's, and opens
/// by the number they have now.
#[tokio::test]
async fn a_person_with_numbers_nobody_has_any_more_is_theirs() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "A", &["NAT-A", "NAT-OLD"], &["MRN-OLD"]).await;
    receive(&svc, "first", &[states(&unknown(), &["NAT-A"])]).await;
    assert_eq!(opens(&svc, "NAT-A").await, NOBODY, "until it is asked");
    searches();
    applied(&svc).await;
    assert_eq!(searches(), 2, "one for each number the message leaves out");
    assert_eq!(opens(&svc, "NAT-A").await, [ehr]);
    assert_eq!(opens(&svc, "NAT-OLD").await, NOBODY);
}

/// The Registry does not know the domain of the old number (PDQm 3.2.0 §2:3.78.4.1.3,
/// Case 4), so it gives it to nobody.
#[tokio::test]
async fn a_number_of_a_domain_the_registry_does_not_know_is_nobodys() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "A", &["NAT-A"], &["MRN-A"]).await;
    let unrecognized = json!({ "resourceType": "OperationOutcome",
        "issue": [{ "severity": "error", "code": "not-found" }] });
    searched(Some(
        ResponseTemplate::new(404)
            .set_body_json(unrecognized)
            .insert_header("content-type", "application/fhir+json"),
    ));
    receive(&svc, "first", &[states(&unknown(), &["NAT-A"])]).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [ehr]);
}

/// Two hospitals became one: the old number is that of an identity merged into another
/// one, which was merged into the patient. They are the same patient.
#[tokio::test]
async fn a_number_of_an_identity_merged_into_the_patient_is_theirs() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "A", &["NAT-A", "NAT-OLD"], &[]).await;
    let (a, between, old) = (unknown(), unknown(), unknown());
    decided(&[merges(&between, &a), merges_with(&old, "NAT-OLD", &between)]);
    receive(&svc, "first", &[states(&a, &["NAT-A"])]).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [ehr]);
    assert_eq!(opens(&svc, "NAT-OLD").await, NOBODY);
}

/// The Registry refuses the search, or does not answer it in time: the message waits,
/// nothing opens, and once it answers the record opens without an operator.
#[tokio::test]
async fn a_message_waits_while_the_registry_does_not_say_whose_a_number_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "A", &["NAT-A", "NAT-OLD"], &[]).await;
    let beside = patient_with_ehr(&svc, "C", &["NAT-C"]).await;
    receive(&svc, "first", &[states(&unknown(), &["NAT-A"])]).await;

    searched(Some(ResponseTemplate::new(503)));
    assert!(apply_next(&svc).await.is_err(), "an error is no answer");
    searched(Some(
        ResponseTemplate::new(200).set_delay(Duration::from_secs(600)),
    ));
    let silent = registry().await;
    let brief = ferrohealth_config::units::Duration::from_millis(500);
    let subscription = subscription_within(&silent.server, brief);
    let turn = Box::pin(svc.pmir_apply_next(Uuid::now_v7(), &subscription)).await;
    assert!(turn.is_err(), "no answer in time: {turn:?}");
    drop(silent);
    for nat in ["NAT-A", "NAT-OLD"] {
        assert_eq!(opens(&svc, nat).await, NOBODY, "{nat}");
    }
    assert_eq!(opens(&svc, "NAT-C").await, [beside], "nobody else notices");
    let state: String =
        sqlx::query_scalar("SELECT state FROM party.pmir_message WHERE message_id = 'first'")
            .fetch_one(&db.pool())
            .await
            .expect("the message reads");
    assert_eq!(state, "received");

    searched(None);
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [ehr]);
}

/// An answer that does not read, or that lists fewer patients than it counts, says
/// nothing about the number: the message is refused as `unanswered`, and a retry asks
/// again.
#[tokio::test]
async fn an_answer_that_settles_nothing_refuses_the_message_until_a_retry() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = unannounced(&svc, "A", &["NAT-A", "NAT-OLD"], &[]).await;
    receive(&svc, "first", &[states(&unknown(), &["NAT-A"])]).await;
    for body in [
        json!({ "resourceType": "Bundle", "type": "history", "total": 0 }),
        json!({ "resourceType": "Bundle", "type": "searchset", "total": 1 }),
    ] {
        searched(Some(
            ResponseTemplate::new(200)
                .set_body_json(&body)
                .insert_header("content-type", "application/fhir+json"),
        ));
        assert_eq!(
            apply(&svc).await,
            Some(refused("first", Refusal::Unanswered)),
            "{body}"
        );
        assert_eq!(opens(&svc, "NAT-A").await, NOBODY, "{body}");
        retry(&svc, "first").await.expect("the operator retries");
    }
    searched(None);
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [ehr]);
}

/// The Registry announces many patients after each other whose `PERSON`s kept an old
/// number of the country and one of a hospital: every record stays open, and a patient
/// without an old number costs no search.
#[tokio::test]
async fn a_load_of_patients_with_old_numbers_leaves_every_record_open() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let mut records = Vec::new();
    for at in 0..6 {
        let (nat, old, local) = (
            format!("NAT-{at}"),
            format!("OLD-{at}"),
            format!("MRN-{at}"),
        );
        let ehr = if at % 2 == 0 {
            unannounced(&svc, "Loaded", &[&nat, &old], &[&local]).await
        } else {
            unannounced(&svc, "Loaded", &[&nat], &[]).await
        };
        records.push((nat, ehr));
    }
    for (nat, _) in &records {
        receive(&svc, nat, &[states(&unknown(), &[nat])]).await;
    }
    for (at, _) in records.iter().enumerate() {
        searches();
        applied(&svc).await;
        assert_eq!(searches(), if at % 2 == 0 { 2 } else { 0 }, "patient {at}");
    }
    for (nat, ehr) in records {
        assert_eq!(opens(&svc, &nat).await, [ehr], "{nat}");
    }
}

/// FerroEHR holds two duplicates as one `PERSON` already: their merge goes through in
/// either order of the message, and nobody has to be asked.
#[tokio::test]
async fn two_duplicates_on_one_person_nobody_was_tied_to_merge() {
    for survivor_first in [false, true] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        let ehr = patient_with_ehr(&svc, "S", &["NAT-1", "NAT-2"]).await;
        let (x, s) = (unknown(), unknown());
        let mut merge = [
            merges_with(&x, "NAT-1", &s),
            states(&s, &["NAT-1", "NAT-2"]),
        ];
        if survivor_first {
            merge.reverse();
        }
        receive(&svc, "merge", &merge).await;
        searches();
        applied(&svc).await;
        assert_eq!(searches(), 0, "survivor first: {survivor_first}");
        for nat in ["NAT-1", "NAT-2"] {
            assert_eq!(opens(&svc, nat).await, [ehr], "{nat}, {survivor_first}");
        }
    }
}

/// A has a `PERSON` and gets a number that the one of a patient nobody announced
/// carries: that number opens the other record no more, from the receipt on, and the
/// other patient's own still does.
#[tokio::test]
async fn a_number_a_tied_patient_gets_no_longer_opens_the_record_it_was_on() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let of_a = patient_with_ehr(&svc, "A", &["NAT-A"]).await;
    let of_b = patient_with_ehr(&svc, "B", &["NAT-B", "NAT-X"]).await;
    let a = unknown();
    receive(&svc, "known", &[states(&a, &["NAT-A"])]).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-X").await, [of_b]);

    receive(&svc, "moved", &[states(&a, &["NAT-A", "NAT-X"])]).await;
    assert_eq!(opens(&svc, "NAT-X").await, NOBODY, "from receipt");
    assert_eq!(
        apply(&svc).await,
        Some(refused("moved", Refusal::Contested))
    );
    for (nat, opened) in [
        ("NAT-X", NOBODY),
        ("NAT-A", vec![of_a]),
        ("NAT-B", vec![of_b]),
    ] {
        assert_eq!(opens(&svc, nat).await, opened, "{nat}");
    }
}

/// A merge states the number of the merged patient, which a `PERSON` of a patient
/// nobody announced carries beside B's: it opens B's record no more from the receipt
/// on, and moves it to nobody.
#[tokio::test]
async fn a_merge_takes_no_record_by_a_number_that_moved() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let of_s = patient_with_ehr(&svc, "S", &["NAT-S"]).await;
    patient_with_ehr(&svc, "B", &["NAT-B", "NAT-X"]).await;
    let (x, s) = (unknown(), unknown());
    receive(&svc, "known", &[states(&s, &["NAT-S"])]).await;
    applied(&svc).await;
    decided(&[states(&unknown(), &["NAT-B"])]);
    let merge = [
        merges_with(&x, "NAT-X", &s),
        states(&s, &["NAT-S", "NAT-X"]),
    ];
    receive(&svc, "merge", &merge).await;
    assert_eq!(opens(&svc, "NAT-X").await, NOBODY, "from receipt");
    assert_eq!(
        apply(&svc).await,
        Some(refused("merge", Refusal::Ambiguous))
    );
    assert_eq!(opens(&svc, "NAT-X").await, NOBODY);
    assert_eq!(opens(&svc, "NAT-S").await, [of_s], "S has their own alone");
}

/// One message deletes B and gives their number to A, who has no `PERSON`: that of B
/// is not A's, whichever of the two it names first.
#[tokio::test]
async fn a_number_of_a_patient_deleted_in_the_same_message_takes_no_record() {
    for deleted_first in [true, false] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        let ehr = patient_with_ehr(&svc, "B", &["NAT-X"]).await;
        let b = unknown();
        receive(&svc, "known", &[states(&b, &["NAT-X"])]).await;
        applied(&svc).await;
        assert_eq!(opens(&svc, "NAT-X").await, [ehr]);
        let mut moved = [
            Notice::Deleted(Box::new(national(&b, &["NAT-X"]))),
            states(&unknown(), &["NAT-X"]),
        ];
        if !deleted_first {
            moved.reverse();
        }
        receive(&svc, "moved", &moved).await;
        applied(&svc).await;
        assert_eq!(
            opens(&svc, "NAT-X").await,
            NOBODY,
            "deleted first: {deleted_first}"
        );
    }
}
