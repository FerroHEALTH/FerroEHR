// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient left alone with a number the Registry stated for two (#8863): they keep their
//! place until the Registry settles it, it is asked ever less often, one it does not answer
//! for holds up nobody else, and an operator reads why they wait. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::NATIONAL;
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, left};
use crate::pmir_person::consumer;
use crate::pmir_refusals::{apply, fhir_patient, receive, trc};
use crate::pmir_registry::{answers_for, decided, left_out, silent_about};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::number::NumberToGive;

/// Who waits for a number nobody else has, as the operator reads it.
async fn listed(svc: &FerroEhrService) -> Vec<NumberToGive> {
    svc.pmir_refused().await.expect("the list").numbers_to_give
}

/// Who waits, why, and how often the Registry was asked.
async fn waits(svc: &FerroEhrService) -> Vec<(String, String, i32)> {
    let listed = listed(svc).await.into_iter();
    listed
        .map(|one| (one.patient, one.reason, one.asked))
        .collect()
}

/// The patients with a claim on a number.
async fn claimants(db: &testkit::TestDb) -> Vec<String> {
    sqlx::query_scalar("SELECT pix_id FROM party.pmir_number_claim ORDER BY pix_id")
        .fetch_all(&db.pool())
        .await
        .expect("the claims")
}

/// Each claim is due, as after the time it waits.
async fn due(db: &testkit::TestDb) {
    sqlx::query("UPDATE party.pmir_number_claim SET ask_at = now()")
        .execute(&db.pool())
        .await
        .expect("the claims are due");
}

/// Two patients with `shared`, whom the Registry then states for the second one alone.
async fn left_alone(svc: &FerroEhrService, shared: &str, own: [&str; 2]) -> Shared {
    let two = Shared::new(svc).await;
    for (id, notice) in [
        ("first", two.first(&[own[0], shared])),
        ("second", two.second(&[own[1], shared])),
        ("decided", two.first(&[own[0]])),
    ] {
        receive(svc, &format!("{id}-{shared}"), &notice).await;
        applied(svc).await;
    }
    two
}

#[tokio::test]
async fn a_patient_whose_read_back_is_refused_keeps_their_place() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = left_alone(&svc, "NAT-N", ["NAT-A", "NAT-B"]).await;
    let (pix, pseudonym, ehr) = two.second.clone();
    // A domain without a type: the message that gives the number is refused whole.
    decided(&[Notice::Updated(Box::new(fhir_patient(
        &pix,
        &[
            (NATIONAL, "NAT-B"),
            (NATIONAL, "NAT-N"),
            (CLINICAL, &pseudonym),
            ("urn:example:untyped", "X-1"),
        ],
    )))]);
    assert_eq!(left(&svc).await, 1, "one is left");
    let turn = apply(&svc).await;
    assert!(
        matches!(turn, Some(Applied::Refused(_, Refusal::UnknownDomainType))),
        "{turn:?}"
    );

    due(&db).await;
    assert_eq!(left(&svc).await, 1, "still one");
    assert_eq!(apply(&svc).await, None, "the same message is stored once");
    assert_eq!(claimants(&db).await, [pix.as_str()], "their place is kept");
    assert_eq!(
        waits(&svc).await,
        [(pix.clone(), "read-back-refused".to_owned(), 1)]
    );

    decided(&two.second(&["NAT-B", "NAT-N"]));
    due(&db).await;
    assert_eq!(left(&svc).await, 1);
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [ehr]);
    assert!(claimants(&db).await.is_empty(), "they have the number");
    assert_eq!(waits(&svc).await, []);
}

#[tokio::test]
async fn a_patient_the_registry_states_the_number_for_no_more_gives_up_their_place() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = left_alone(&svc, "NAT-N", ["NAT-A", "NAT-B"]).await;
    decided(&two.second(&["NAT-B"]));
    assert_eq!(left(&svc).await, 1, "one is left");
    assert!(claimants(&db).await.is_empty(), "nothing to wait for");
}

#[tokio::test]
async fn a_patient_the_registry_is_silent_about_holds_up_nobody() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pairs = [
        left_alone(&svc, "NAT-N", ["NAT-A", "NAT-B"]).await,
        left_alone(&svc, "NAT-M", ["NAT-C", "NAT-D"]).await,
    ];
    let numbers = ["NAT-N", "NAT-M"];
    // The one asked about first is the one without an answer.
    let silent = usize::from(pairs[1].second.0 < pairs[0].second.0);
    let other = 1 - silent;
    let pix = pairs[silent].second.0.clone();
    sqlx::query("UPDATE party.pmir_number_claim SET ask_at = '2026-01-01T00:00:00Z'")
        .execute(&db.pool())
        .await
        .expect("both are due since one moment");
    silent_about(&pix);

    assert_eq!(left(&svc).await, 2, "both are asked about");
    applied(&svc).await;
    assert_eq!(
        trc(&svc, NATIONAL, numbers[other]).await,
        [pairs[other].second.2],
        "the other patient has their number"
    );
    assert_eq!(
        waits(&svc).await,
        [(pix.clone(), "registry-silent".to_owned(), 1)]
    );
    assert_eq!(left(&svc).await, 0, "nobody is due");

    sqlx::query("UPDATE party.pmir_number_claim SET ask_at = now(), asked = 6")
        .execute(&db.pool())
        .await
        .expect("the seventh time is due");
    assert_eq!(left(&svc).await, 1);
    let far: bool = sqlx::query_scalar(
        "SELECT bool_and(ask_at > now() + interval '30 minutes' \
                     AND ask_at <= now() + interval '1 hour') FROM party.pmir_number_claim",
    )
    .fetch_one(&db.pool())
    .await
    .expect("when it is asked again");
    assert!(
        far,
        "after many times without an answer it is asked in an hour"
    );

    answers_for(&pix);
    due(&db).await;
    assert_eq!(left(&svc).await, 1);
    applied(&svc).await;
    assert_eq!(
        trc(&svc, NATIONAL, numbers[silent]).await,
        [pairs[silent].second.2]
    );
    assert_eq!(waits(&svc).await, []);
}

#[tokio::test]
async fn a_patient_the_registry_does_not_know_waits_and_is_listed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = left_alone(&svc, "NAT-N", ["NAT-A", "NAT-B"]).await;
    left_out(&two.second.0);
    assert_eq!(left(&svc).await, 1);
    assert_eq!(
        waits(&svc).await,
        [(two.second.0.clone(), "patient-unknown".to_owned(), 1)]
    );
    assert_eq!(claimants(&db).await, [two.second.0.as_str()]);
    let shown = serde_json::to_string(&listed(&svc).await).expect("the list as JSON");
    assert!(!shown.contains("NAT-"), "no number is shown");
}
