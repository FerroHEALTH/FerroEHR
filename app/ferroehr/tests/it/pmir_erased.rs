// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity feed after the erasure of a PERSON it was bound to (#8686, GDPR
//! Art. 17): no message makes the PERSON again, the undoing of a merge with one of
//! the two erased is worked in, and the messages after it too. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves it to the Consumer: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::versioning::committer::with_committer;
use ihe_iti::pmir::server::notification::Notice;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::object;
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_no_holder::{announced, applied, receive_merge, receive_revert};
use crate::pmir_one_number::{both, given};
use crate::pmir_person::{Patient, declared, states, versions};
use crate::pmir_refusals::{
    apply, consumer, fhir_patient, merged, national, receive, refused, trc,
};
use crate::policy_fixtures::create;

/// Erases the one PERSON the store holds.
pub(crate) async fn erase_the_one(db: &testkit::TestDb, svc: &FerroEhrService) {
    let held: Vec<VoId> =
        sqlx::query_scalar("SELECT vo_id FROM party.vo_head WHERE kind = 'PERSON'")
            .fetch_all(&db.pool())
            .await
            .expect("the PERSONs");
    let [person] = held.as_slice() else {
        panic!("one PERSON: {held:?}");
    };
    svc.physical_party_delete(*person).await.expect("erased");
}

/// The Registry goes on to announce a patient whose PERSON was erased here. Nobody is
/// made for them, and one somebody registers is theirs again.
#[tokio::test]
async fn an_erased_patient_is_not_made_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let known = Patient::registered(&svc).await;
    let stated = || [states(&known.pix, &["NAT-A"], &[&known.pseudonym])];
    receive(&svc, "first", &stated()).await;
    applied(&svc).await;
    erase_the_one(&db, &svc).await;
    for id in ["second", "third"] {
        receive(&svc, id, &stated()).await;
        applied(&svc).await;
        assert_eq!(versions(&db).await, 0, "{id} makes no PERSON");
    }
    let by_hand = patient(
        "Registered",
        &[identifier(NATIONAL, "NAT-A", "NI")],
        &[identifier(CLINICAL, &known.pseudonym, "PI")],
    );
    create(&svc, PartyKind::Person, &by_hand)
        .await
        .expect("somebody registers them");
    receive(&svc, "fourth", &stated()).await;
    applied(&svc).await;
    assert_eq!(declared(&db).await, [vec![known.pseudonym.clone()]]);
    let bound: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.pmir_identity \
         WHERE pix_id = $1 AND person_id IS NOT NULL AND erased_at IS NULL",
    )
    .bind(&known.pix)
    .fetch_one(&db.pool())
    .await
    .expect("the identity");
    assert_eq!(bound, 1, "the PERSON somebody registered is theirs");
}

/// What a refused message says of an erased PERSON goes, and its retry makes nobody.
#[tokio::test]
async fn a_refused_message_says_nothing_of_an_erased_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    let taken = [Notice::Updated(Box::new(fhir_patient(
        &a.pix,
        &[
            (NATIONAL, "NAT-A"),
            (NATIONAL, "NAT-B"),
            ("urn:oid:2.999.8857", "OTHER-1"),
        ],
    )))];
    receive(&svc, "taken", &taken).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("taken", Refusal::UnknownDomainType))
    );
    svc.physical_party_delete(object(&a.uid))
        .await
        .expect("erased");
    let events: String = sqlx::query_scalar(
        "SELECT events::text FROM party.pmir_message WHERE message_id = 'taken'",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the message");
    assert_eq!(events, "[]");
    Box::pin(with_committer(
        Some(crate::pmir_operator::operator()),
        svc.pmir_retry("taken"),
    ))
    .await
    .expect("retried");
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, [b.ehr]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, Vec::<EhrId>::new());
}

/// The merged person was erased: the undoing takes their record off the survivor.
#[tokio::test]
async fn an_undone_merge_of_an_erased_person_takes_their_record_off_the_survivor() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    receive_merge(&svc, &a, &b).await;
    applied(&svc).await;
    svc.physical_party_delete(object(&a.uid))
        .await
        .expect("erased");
    receive_revert(&svc, &a, &b).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, [b.ehr]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, Vec::<EhrId>::new());
    let left: String = sqlx::query_scalar("SELECT subjects::text FROM party.pmir_merge")
        .fetch_one(&db.pool())
        .await
        .expect("the merge");
    assert_eq!(left, "[]", "the merge names no record of theirs");
    receive(
        &svc,
        "after",
        &[Notice::Updated(Box::new(national(&b.pix, &["NAT-B"])))],
    )
    .await;
    applied(&svc).await;
}

/// The survivor was erased: the undoing is worked in, and the feed goes on.
#[tokio::test]
async fn an_undone_merge_into_an_erased_person_does_not_stop_the_feed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, b] = announced(&svc).await;
    // Another patient tells the type of the domain once B is gone.
    crate::pmir_no_holder::known(&svc, "C", "NAT-C").await;
    receive_merge(&svc, &a, &b).await;
    applied(&svc).await;
    svc.physical_party_delete(object(&b.uid))
        .await
        .expect("erased");
    receive_revert(&svc, &a, &b).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, Vec::<EhrId>::new());
    receive(
        &svc,
        "after",
        &[Notice::Updated(Box::new(national(&a.pix, &["NAT-A"])))],
    )
    .await;
    applied(&svc).await;
}

/// Tries the message `id` again, which applies.
async fn retried(svc: &FerroEhrService, id: &str) {
    let operator = Some(crate::pmir_operator::operator());
    Box::pin(with_committer(operator, svc.pmir_retry(id)))
        .await
        .expect("retried");
    applied(svc).await;
}

/// A message disputes an identifier of the erased person: the patient it is about is
/// another, who gets their PERSON, and the number once the erased one has it no more.
#[tokio::test]
async fn a_patient_who_disputes_an_identifier_with_the_erased_gets_their_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let (gone, other) = (
        Patient::registered(&svc).await,
        Patient::registered(&svc).await,
    );
    let first = [states(&gone.pix, &["NAT-A"], &[&gone.pseudonym])];
    receive(&svc, "first", &first).await;
    applied(&svc).await;
    let disputed = [states(&other.pix, &["NAT-A"], &[&other.pseudonym])];
    receive(&svc, "disputed", &disputed).await;
    applied(&svc).await;
    let record = trc(&svc, NATIONAL, "NAT-A").await;
    assert_eq!(
        both(&svc).await,
        [(Some(gone.pix), vec![other.pix.clone()])]
    );
    let person: VoId = sqlx::query_scalar(
        "SELECT holder_id FROM party.binding_record_subject WHERE subject_id = $1",
    )
    .bind(&gone.pseudonym)
    .fetch_one(&db.pool())
    .await
    .expect("their PERSON");
    svc.physical_party_delete(person).await.expect("erased");
    assert_eq!(declared(&db).await, [vec![other.pseudonym.clone()]]);
    given(&svc).await;
    let others = trc(&svc, NATIONAL, "NAT-A").await;
    assert_eq!(others.len(), 1, "the other one's record");
    assert_ne!(others, record);
    receive(&svc, "again", &disputed).await;
    applied(&svc).await;
    assert_eq!(declared(&db).await, [vec![other.pseudonym.clone()]]);
    assert_eq!(both(&svc).await, []);
}

/// A refused message gives another identity the record subject of the erased person: it is
/// the same patient, and nobody is made for them.
#[tokio::test]
async fn another_identity_with_the_record_of_the_erased_makes_nobody() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let gone = Patient::registered(&svc).await;
    let first = [states(&gone.pix, &["NAT-A"], &[&gone.pseudonym])];
    receive(&svc, "first", &first).await;
    applied(&svc).await;
    let double = [states("double", &["NAT-B"], &[&gone.pseudonym])];
    receive(&svc, "held", &double).await;
    let turn = apply(&svc).await;
    assert!(matches!(turn, Some(Applied::Refused(..))), "{turn:?}");
    erase_the_one(&db, &svc).await;
    retried(&svc, "held").await;
    receive(&svc, "again", &double).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 0, "no PERSON");
}

/// The Registry merges the erased patient into a new identity, which carries their record
/// subject: neither the merge nor a message after it makes the PERSON again.
#[tokio::test]
async fn a_merge_into_a_new_identity_makes_no_erased_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let gone = Patient::registered(&svc).await;
    let first = [states(&gone.pix, &["NAT-A"], &[&gone.pseudonym])];
    receive(&svc, "first", &first).await;
    applied(&svc).await;
    erase_the_one(&db, &svc).await;
    let survivor = || states("survivor", &["NAT-A"], &[&gone.pseudonym]);
    let merge = Notice::Merged(Box::new(merged(&gone.pix, "survivor")));
    receive(&svc, "merge", &[merge, survivor()]).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 0, "the merge makes no PERSON");
    receive(&svc, "update", &[survivor()]).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 0, "the update makes no PERSON");
}
