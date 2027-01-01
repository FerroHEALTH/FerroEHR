// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whoever opens a record is told that documents of the patient can be missing, while a
//! merge or a pseudonym of theirs waits for an administrator (#8877). PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use std::collections::BTreeSet;

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::versioning::committer::with_committer;

use crate::fixtures::record_notices;
use crate::patient_index::NATIONAL;
use crate::pmir_approval::{approved, merged_on};
use crate::pmir_doubt_record::{restricted, writes};
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_refusals::apply;
use crate::pmir_signed_in::{person, worked_in};
use crate::pmir_waiting::{Held, Pair, waiting};

/// Since when whoever opens each of `ehrs` is told of a doubt.
async fn told<const N: usize>(
    svc: &FerroEhrService,
    ehrs: [EhrId; N],
) -> [Option<jiff::Timestamp>; N] {
    let mut told = [None; N];
    for (one, ehr) in told.iter_mut().zip(ehrs) {
        *one = record_notices(svc, ehr).await.in_doubt_since;
    }
    told
}

/// Since when the one thing that waits does.
async fn since(db: &testkit::TestDb) -> Option<jiff::Timestamp> {
    let since: jiff_sqlx::Timestamp = sqlx::query_scalar("SELECT since FROM party.pmir_waiting")
        .fetch_one(&db.pool())
        .await
        .expect("one thing waits");
    Some(since.to_jiff())
}

/// The record of either patient of a merge that waits says so, whichever of the two is
/// `held`, and a third patient's does not.
async fn tells_both(held: (Held, Held)) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, held).await;
    let third = Patient::registered(&svc).await;
    let ehrs = [pair.eva.ehr, pair.ben.ehr, third.ehr];
    assert_eq!(told(&svc, ehrs).await, [None; 3], "before");

    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let since = since(&db).await;
    assert_eq!(told(&svc, ehrs).await, [since, since, None], "it waits");
}

#[tokio::test]
async fn a_merge_that_waits_for_the_survivor_is_told_in_both_records() {
    tells_both((Held::SignIn, Held::Nothing)).await;
}

#[tokio::test]
async fn a_merge_that_waits_for_the_merged_patient_is_told_in_both_records() {
    tells_both((Held::Nothing, Held::Represented)).await;
}

#[tokio::test]
async fn an_approved_merge_is_told_no_longer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let ehrs = [pair.eva.ehr, pair.ben.ehr];
    let waits = since(&db).await;

    approved(&svc).await;
    assert_eq!(told(&svc, ehrs).await, [waits; 2], "until it is applied");
    apply(&svc).await.expect("it is applied");

    pair.assert_merged(&db, &svc).await;
    assert_eq!(told(&svc, ehrs).await, [None; 2]);
}

#[tokio::test]
async fn a_merge_the_registry_undoes_is_told_no_longer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let ehrs = [pair.eva.ehr, pair.ben.ehr];
    assert_eq!(told(&svc, ehrs).await, [since(&db).await; 2], "it waits");

    worked_in(&svc, "undone", &pair.apart()).await;

    assert_eq!(told(&svc, ehrs).await, [None; 2]);
}

/// The survivor Ben waits for is merged into Cara: her documents are the ones Ben's record
/// can miss by then.
#[tokio::test]
async fn a_survivor_merged_on_is_followed_to_the_patient_who_has_the_records() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    let cara = Patient::registered(&svc).await;
    person(&svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&svc, "cara", &[known]).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let ehrs = [pair.ben.ehr, pair.eva.ehr, cara.ehr];
    let since = since(&db).await;
    assert_eq!(told(&svc, ehrs).await, [since, since, None], "before");

    worked_in(&svc, "on", &merged_on(&pair, &cara)).await;

    assert_eq!(told(&svc, ehrs).await, [since; 3]);
}

/// No number of the patient finds the record under a pseudonym that waits, so their own
/// record and that one both say that documents can be missing.
#[tokio::test]
async fn a_pseudonym_that_waits_is_told_in_the_record_it_names_too() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let other = Patient::registered(&svc).await;
    let own = [pair.eva.pseudonym.as_str(), other.pseudonym.as_str()];
    let ehrs = [pair.eva.ehr, other.ehr, pair.ben.ehr];

    worked_in(&svc, "second", &[states(&pair.eva.pix, &["NAT-EVA"], &own)]).await;
    let since = since(&db).await;
    assert_eq!(told(&svc, ehrs).await, [since, since, None], "it waits");
    let beside = svc.records_beside(VoId(pair.eva_person)).await;
    assert_eq!(
        beside.expect("the stores answer"),
        BTreeSet::from([other.ehr])
    );

    approved(&svc).await;
    apply(&svc).await.expect("it is applied");
    assert_eq!(told(&svc, ehrs).await, [None; 3], "approved");
}

/// A merge that waits closes no record, and a restriction of one patient stays theirs.
#[tokio::test]
async fn a_record_that_tells_of_a_merge_takes_documents_and_no_restriction() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    writes(&svc, pair.eva.ehr).await.expect("Eva's takes one");
    writes(&svc, pair.ben.ehr).await.expect("Ben's takes one");
    svc.restrict_processing(pair.ben.ehr, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    svc.settle_records_in_doubt().await.expect("the next look");

    assert!(restricted(&db.pool(), pair.ben.ehr).await, "Ben's");
    assert!(!restricted(&db.pool(), pair.eva.ehr).await, "Eva's");
}

#[tokio::test]
async fn an_erased_patient_who_waited_leaves_nothing_to_tell() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let ehrs = [pair.eva.ehr];
    assert_eq!(told(&svc, ehrs).await, [since(&db).await], "before");
    let ben = VoId(pair.ben_person);
    let beside = svc.records_beside(ben).await.expect("the stores answer");
    assert_eq!(beside, BTreeSet::from(ehrs), "the record that stays");

    svc.physical_party_delete(ben).await.expect("erased");

    assert_eq!(waiting(&db).await, 0);
    assert_eq!(told(&svc, ehrs).await, [None]);
    let beside = svc.records_beside(VoId(pair.eva_person)).await;
    assert_eq!(beside.expect("the stores answer"), BTreeSet::new());
}

/// The erasure of a patient who waits names the record that stays, which is recorded as
/// read by whoever runs it.
#[tokio::test]
async fn naming_the_record_that_stays_is_recorded() {
    let db = testkit::db().await.expect("testkit database");
    let audit = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..Default::default()
    };
    let (sender, handle) = ferroehr::system_log::sender::start(audit, None, db.pool())
        .await
        .expect("the audit sender");
    let svc = consumer(&db).await.with_audit(sender);
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let beside = with_committer(Some(operator()), svc.records_beside(VoId(pair.ben_person)))
        .await
        .expect("the stores answer");
    assert_eq!(beside, BTreeSet::from([pair.eva.ehr]));

    drop(svc);
    handle.shutdown(std::time::Duration::from_secs(5)).await;
    let read: Vec<String> = sqlx::query_scalar(
        "SELECT ehr_id::text FROM audit.access_trail \
         WHERE action = 'R' AND resource_id = 'record-in-doubt:ehr-wide'",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the trail reads");
    assert_eq!(read, [pair.eva.ehr.to_string()]);
}
