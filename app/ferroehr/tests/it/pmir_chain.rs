// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Merges that follow one another, and their reverts: each record subject
//! goes back to its own `PERSON` from the one that holds it by then. PMIR
//! 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities:
//! the rules are our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, identifier, patient, sorted};
use crate::pmir_no_holder::{Known, applied, known, next};
use crate::pmir_refusals::{
    FEED, apply, consumer, merged, message, national, receive, refused, sender, trc,
};
use crate::pmir_registry::decided;
use crate::policy_fixtures::{create, delete};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::types::PartyKind;

/// The national identifiers of the patients [`announced`] stores, in order.
const NATS: [&str; 4] = ["NAT-A", "NAT-B", "NAT-C", "NAT-D"];

/// A pseudonym, and the same one written in upper case.
const PSEUDONYM: &str = "0b9c3a52-7d1e-4f60-8a2b-3c4d5e6f7a8b";
const PSEUDONYM_UPPER: &str = "0B9C3A52-7D1E-4F60-8A2B-3C4D5E6F7A8B";

/// The Registry stating that `patient` carries `values`.
fn states(patient: &Known, values: &[&str]) -> Notice {
    Notice::Updated(Box::new(national(&patient.pix, values)))
}

/// The Registry stating that `gone` is merged into `survivor`.
fn merges(gone: &Known, survivor: &Known) -> Notice {
    Notice::Merged(Box::new(merged(&gone.pix, &survivor.pix)))
}

/// Four patients, each bound to its identity and with an EHR of its own.
async fn announced(svc: &FerroEhrService) -> [Known; 4] {
    let all = [
        known(svc, "A", NATS[0]).await,
        known(svc, "B", NATS[1]).await,
        known(svc, "C", NATS[2]).await,
        known(svc, "D", NATS[3]).await,
    ];
    let bound: Vec<Notice> = all
        .iter()
        .zip(NATS)
        .map(|(patient, nat)| states(patient, &[nat]))
        .collect();
    receive(svc, "bind", &bound).await;
    applied(svc).await;
    all
}

/// Merges the patient at `at` into the next one, which then carries every
/// identifier up to its own, and applies it.
async fn merge_on(svc: &FerroEhrService, all: &[Known], at: usize) {
    let (gone, survivor) = (&all[at], &all[at + 1]);
    let id = format!("merge-{at}");
    let notices = [merges(gone, survivor), states(survivor, &NATS[..=at + 1])];
    receive(svc, &id, &notices).await;
    applied(svc).await;
}

/// The EHRs the holder of each of `nats` reaches.
async fn reach<const N: usize>(svc: &FerroEhrService, nats: [&str; N]) -> [Vec<EhrId>; N] {
    let mut reached = [const { Vec::new() }; N];
    for (slot, nat) in reached.iter_mut().zip(nats) {
        *slot = trc(svc, NATIONAL, nat).await;
    }
    reached
}

#[tokio::test]
async fn the_first_of_a_chain_of_three_gets_its_record_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    merge_on(&svc, &all, 1).await;
    let three = sorted(vec![a.ehr, b.ehr, c.ehr]);
    assert_eq!(reach(&svc, ["NAT-C"]).await, [three]);

    let revert = [states(a, &["NAT-A"]), states(c, &["NAT-B", "NAT-C"])];
    receive(&svc, "revert-a", &revert).await;
    let two = sorted(vec![b.ehr, c.ehr]);
    assert_eq!(
        reach(&svc, ["NAT-A", "NAT-C"]).await,
        [vec![], two.clone()],
        "from receipt the last survivor no longer reaches A's record"
    );
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-A", "NAT-B", "NAT-C"]).await,
        [vec![a.ehr], two.clone(), two]
    );

    let revert = [states(b, &["NAT-B"]), states(c, &["NAT-C"])];
    receive(&svc, "revert-b", &revert).await;
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-A", "NAT-B", "NAT-C"]).await,
        [vec![a.ehr], vec![b.ehr], vec![c.ehr]],
        "the second merge no longer counts A's record as B's"
    );
}

#[tokio::test]
async fn the_first_of_a_chain_of_four_gets_its_record_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, d] = &all;
    for at in 0..3 {
        merge_on(&svc, &all, at).await;
    }
    let revert = [states(a, &["NAT-A"]), states(d, &NATS[1..])];
    receive(&svc, "revert", &revert).await;
    let three = sorted(vec![b.ehr, c.ehr, d.ehr]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-D").await, three);
    applied(&svc).await;
    assert_eq!(reach(&svc, ["NAT-A", "NAT-D"]).await, [vec![a.ehr], three]);
}

#[tokio::test]
async fn the_middle_of_a_chain_leaves_with_the_patient_merged_into_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    merge_on(&svc, &all, 1).await;

    let revert = [states(b, &["NAT-A", "NAT-B"]), states(c, &["NAT-C"])];
    receive(&svc, "revert-b", &revert).await;
    assert_eq!(reach(&svc, ["NAT-C"]).await, [vec![c.ehr]]);
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-B", "NAT-C"]).await,
        [sorted(vec![a.ehr, b.ehr]), vec![c.ehr]],
        "A is still merged into B"
    );

    let revert = [states(a, &["NAT-A"]), states(b, &["NAT-B"])];
    receive(&svc, "revert-a", &revert).await;
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-A", "NAT-B", "NAT-C"]).await,
        [vec![a.ehr], vec![b.ehr], vec![c.ehr]]
    );
}

#[tokio::test]
async fn a_revert_that_waits_holds_through_the_merges_applied_before_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b, c, _] = &announced(&svc).await;
    let merge = [merges(a, b), states(b, &NATS[..2])];
    receive(&svc, "merge-a", &merge).await;
    let revert = [states(a, &["NAT-A"]), states(b, &["NAT-B"])];
    receive(&svc, "revert-a", &revert).await;
    let onward = [merges(b, c), states(c, &["NAT-B", "NAT-C"])];
    receive(&svc, "merge-b", &onward).await;

    // The Registry is asked before the revert and the next merge are decided there.
    decided(&merge);
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-B"]).await,
        [vec![b.ehr]],
        "the merge is applied and its revert is known"
    );
    decided(&revert);
    decided(&onward);
    applied(&svc).await;
    applied(&svc).await;
    let two = sorted(vec![b.ehr, c.ehr]);
    assert_eq!(reach(&svc, ["NAT-A", "NAT-C"]).await, [vec![a.ehr], two]);
}

#[tokio::test]
async fn a_refused_revert_holds_through_the_next_merge() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    delete(&svc, PartyKind::Person, &next(&a.uid)).await;
    let revert = [states(a, &["NAT-A"]), states(b, &["NAT-B"])];
    receive(&svc, "revert-a", &revert).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("revert-a", Refusal::NoHolder))
    );
    let notices = [merges(b, c), states(c, &["NAT-B", "NAT-C"])];
    receive(&svc, "merge-b", &notices).await;
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-C"]).await,
        [sorted(vec![b.ehr, c.ehr])],
        "A's record moved on with B's and stays withheld"
    );
}

#[tokio::test]
async fn a_patient_merged_into_another_survivor_leaves_the_first() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    let notices = [
        merges(a, c),
        states(b, &["NAT-B"]),
        states(c, &["NAT-A", "NAT-C"]),
    ];
    receive(&svc, "again", &notices).await;
    assert_eq!(reach(&svc, ["NAT-B"]).await, [vec![b.ehr]]);
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-B", "NAT-C"]).await,
        [vec![b.ehr], sorted(vec![a.ehr, c.ehr])]
    );
}

#[tokio::test]
async fn a_revert_that_arrives_twice_changes_nothing_the_second_time() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    merge_on(&svc, &all, 1).await;
    let revert = || [states(a, &["NAT-A"]), states(c, &["NAT-B", "NAT-C"])];
    let apart = [vec![a.ehr], sorted(vec![b.ehr, c.ehr])];
    receive(&svc, "revert", &revert()).await;
    applied(&svc).await;
    assert_eq!(reach(&svc, ["NAT-A", "NAT-C"]).await, apart);

    let again = svc
        .pmir_receive(
            &sender(),
            Some("application/fhir+json"),
            &message("revert", &revert()),
            FEED,
        )
        .await
        .expect("the redelivery is acknowledged");
    assert!(!again.stored, "one message is stored once");
    assert_eq!(apply(&svc).await, None);
    assert_eq!(reach(&svc, ["NAT-A", "NAT-C"]).await, apart);

    receive(&svc, "revert-again", &revert()).await;
    assert_eq!(reach(&svc, ["NAT-A", "NAT-C"]).await, apart);
    applied(&svc).await;
    assert_eq!(reach(&svc, ["NAT-A", "NAT-C"]).await, apart);
}

/// A record subject a steward moved by hand back to its own `PERSON` stays named
/// by the second merge.
#[tokio::test]
async fn a_merge_that_names_a_record_moved_by_hand_is_reverted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let all = announced(&svc).await;
    let [a, b, c, _] = &all;
    merge_on(&svc, &all, 0).await;
    merge_on(&svc, &all, 1).await;
    let revert = [states(a, &["NAT-A"]), states(c, &["NAT-B", "NAT-C"])];
    receive(&svc, "revert-a", &revert).await;
    applied(&svc).await;
    let named = sqlx::query(
        "UPDATE party.pmir_merge later SET subjects = later.subjects || earlier.subjects \
         FROM party.pmir_merge earlier \
         WHERE later.reverted_by IS NULL AND earlier.reverted_by IS NOT NULL",
    )
    .execute(&db.pool())
    .await
    .expect("the second merge names A's record again");
    assert_eq!(named.rows_affected(), 1);

    let revert = [states(b, &["NAT-B"]), states(c, &["NAT-C"])];
    receive(&svc, "revert-b", &revert).await;
    applied(&svc).await;
    assert_eq!(
        reach(&svc, ["NAT-A", "NAT-B", "NAT-C"]).await,
        [vec![a.ehr], vec![b.ehr], vec![c.ehr]]
    );
}

/// The ids of the record subjects the `PERSON` of the version `uid` declares.
async fn declared(db: &testkit::TestDb, uid: &str) -> Vec<String> {
    let person: Uuid = uid
        .split("::")
        .next()
        .and_then(|id| id.parse().ok())
        .expect("a version uid");
    sqlx::query_scalar(
        "SELECT subject_id FROM party.binding_record_subject WHERE holder_id = $1 \
         ORDER BY ordinal",
    )
    .bind(person)
    .fetch_all(&db.pool())
    .await
    .expect("the record subjects read")
}

/// One reference names one `PERSON`, in the case it is written in, so two can
/// declare one reference in two cases. Each keeps its own through a merge.
#[tokio::test]
async fn a_reference_both_patients_declared_stays_with_both() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let mut both = Vec::new();
    for (name, nat, subject) in [("A", "NAT-A", PSEUDONYM), ("B", "NAT-B", PSEUDONYM_UPPER)] {
        let body = patient(
            name,
            &[identifier(NATIONAL, nat, "NI")],
            &[identifier(CLINICAL, subject, "PI")],
        );
        let (_, uid) = create(&svc, PartyKind::Person, &body)
            .await
            .expect("the patient commits");
        both.push((uid, Uuid::now_v7().to_string(), nat));
    }
    let [(uid_a, a, _), (uid_b, b, _)] = both.as_slice() else {
        panic!("two patients");
    };
    let apart = [
        Notice::Updated(Box::new(national(a, &["NAT-A"]))),
        Notice::Updated(Box::new(national(b, &["NAT-B"]))),
    ];
    receive(&svc, "bind", &apart).await;
    applied(&svc).await;
    let merge = [
        Notice::Merged(Box::new(merged(a, b))),
        Notice::Updated(Box::new(national(b, &["NAT-A", "NAT-B"]))),
    ];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    receive(&svc, "revert", &apart).await;
    applied(&svc).await;
    assert_eq!(declared(&db, uid_a).await, [PSEUDONYM]);
    assert_eq!(declared(&db, uid_b).await, [PSEUDONYM_UPPER]);
}
