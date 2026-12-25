// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ITI-93 message whose record subject or identifier finds no live
//! `PERSON` is refused whole, and no `PERSON` gives anything up (#8241).
//! PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: the rule is our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, identifier, patient, sorted};
use crate::pmir_refusals::{apply, consumer, merged, national, receive, refused, trc};
use crate::policy_fixtures::{create, delete};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::versioning::committer::with_committer;

/// A patient `PERSON` the Registry knows.
pub(crate) struct Known {
    /// The Registry's `Patient.id`.
    pub(crate) pix: String,
    /// The `PERSON`'s first version.
    pub(crate) uid: String,
    /// The EHR its record subject names.
    pub(crate) ehr: EhrId,
}

/// A patient `PERSON` carrying the national identifier `national`, with a
/// record subject and an EHR on it, not yet announced.
pub(crate) async fn known(svc: &FerroEhrService, name: &str, national: &str) -> Known {
    let pseudonym = Uuid::now_v7().to_string();
    let (_, uid) = create(
        svc,
        PartyKind::Person,
        &patient(
            name,
            &[identifier(NATIONAL, national, "NI")],
            &[identifier(CLINICAL, &pseudonym, "PI")],
        ),
    )
    .await
    .expect("the patient commits");
    Known {
        pix: Uuid::now_v7().to_string(),
        uid,
        ehr: create_ehr_subject(svc, &SubjectRef::person(&pseudonym, CLINICAL)).await,
    }
}

/// The patients A and B, each bound to its identity.
pub(crate) async fn announced(svc: &FerroEhrService) -> [Known; 2] {
    let both = [
        known(svc, "A", "NAT-A").await,
        known(svc, "B", "NAT-B").await,
    ];
    let [a, b] = &both;
    receive(
        svc,
        "bind",
        &[
            Notice::Updated(Box::new(national(&a.pix, &["NAT-A"]))),
            Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
        ],
    )
    .await;
    applied(svc).await;
    both
}

/// Applies the next message, which applies.
pub(crate) async fn applied(svc: &FerroEhrService) {
    let turn = apply(svc).await;
    assert!(matches!(turn, Some(Applied::Applied(_))), "{turn:?}");
}

/// The merge of `a` into `b` as the Registry sends it.
pub(crate) async fn receive_merge(svc: &FerroEhrService, a: &Known, b: &Known) {
    receive(
        svc,
        "merge",
        &[
            Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
            Notice::Updated(Box::new(national(&b.pix, &["NAT-A", "NAT-B"]))),
        ],
    )
    .await;
}

/// The revert of the merge of `a` into `b`.
pub(crate) async fn receive_revert(svc: &FerroEhrService, a: &Known, b: &Known) {
    receive(
        svc,
        "revert",
        &[
            Notice::Updated(Box::new(national(&a.pix, &["NAT-A"]))),
            Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
        ],
    )
    .await;
}

/// The uid of the version after the one `uid` names, on the same system.
pub(crate) fn next(uid: &str) -> String {
    let base = uid.strip_suffix("::1").expect("a first version");
    format!("{base}::2")
}

#[tokio::test]
async fn a_merge_into_a_deleted_person_is_refused_and_the_merged_patient_keeps_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    delete(&svc, PartyKind::Person, &b.uid).await;
    receive_merge(&svc, &a, &b).await;
    assert_eq!(apply(&svc).await, Some(refused("merge", Refusal::NoHolder)));
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-A").await,
        vec![a.ehr],
        "A still reaches the record"
    );
}

#[tokio::test]
async fn a_revert_onto_a_deleted_person_is_refused_and_the_survivor_keeps_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    receive_merge(&svc, &a, &b).await;
    applied(&svc).await;
    delete(&svc, PartyKind::Person, &next(&a.uid)).await;
    receive_revert(&svc, &a, &b).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("revert", Refusal::NoHolder))
    );
    // NOTE: our own design (#5725), the settlement lifts the split made at receipt, so the
    // reads show what the survivor still declares.
    Box::pin(with_committer(
        Some(crate::pmir_operator::operator()),
        svc.pmir_settle("revert", Decision::LiftSplits, "A's PERSON is deleted"),
    ))
    .await
    .expect("the settlement commits");
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-B").await,
        sorted(vec![a.ehr, b.ehr]),
        "the survivor declares both record subjects"
    );
}

#[tokio::test]
async fn a_revert_whose_survivor_was_deleted_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    receive_merge(&svc, &a, &b).await;
    applied(&svc).await;
    delete(&svc, PartyKind::Person, &next(&b.uid)).await;
    receive_revert(&svc, &a, &b).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("revert", Refusal::NoHolder)),
        "the record subject A lost is not found on a deleted PERSON"
    );
}

#[tokio::test]
async fn an_identifier_announced_for_a_deleted_person_is_refused_and_stays_where_it_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    delete(&svc, PartyKind::Person, &b.uid).await;
    receive(
        &svc,
        "link",
        &[Notice::Updated(Box::new(national(
            &b.pix,
            &["NAT-B", "NAT-B2"],
        )))],
    )
    .await;
    assert_eq!(apply(&svc).await, Some(refused("link", Refusal::NoHolder)));
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, vec![a.ehr]);
}
