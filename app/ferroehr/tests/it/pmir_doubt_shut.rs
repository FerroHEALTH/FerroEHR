// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record whose wrong answer was taken back opens for nobody from that moment on, while
//! the `PERSON` of the patient named still declares its pseudonym (#8847). Nothing here
//! answers for the Registry. No openEHR spec governs it: our own design.

use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use uuid::Uuid;

use crate::access_eval_examples::{
    PIXM, access, care_of, decided, declaring, ehr_of, noon, person, policy, relate_as_adt,
    two_wards, update_as_adt,
};
use crate::fixtures::create_ehr_for_party;
use crate::pmir_doubt::Two;
use crate::pmir_doubt_answer::{answers, leaves_out};
use crate::pmir_doubt_sorted::own_record;
use crate::pmir_doubt_taken::{apart_in_silence, withdraws};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, declared, expected, states};
use crate::pmir_refusals::{national, receive};
use crate::policy_fixtures::{create, granting};
use ferroehr::access_eval::procedure::Outcome;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::ToDo;
use ferroehr::service::demographic::types::PartyKind;
use openehr_rm::draft::access_control::terminology::Refusal;

/// The record in doubt, answered wrongly to be the first one's and worked in, and then
/// taken back with no message after it; and the first one's own record.
async fn taken_back(svc: &FerroEhrService, db: &testkit::TestDb) -> (Two, EhrId) {
    let two = apart_in_silence(svc).await;
    let own = own_record(svc, &two.of_first).await;
    answers(svc, &two, Some(&two.first))
        .await
        .expect("answered");
    leaves_out(svc, &two, "the-next").await;
    let [first, _] = two.reached(svc).await;
    assert!(first.contains(&two.ehr), "it opens for them: {first:?}");

    withdraws(svc, two.ehr).await.expect("taken back");
    let theirs: &[&str] = &[&two.of_first, &two.doubtful];
    assert_eq!(
        declared(db).await,
        expected(&[theirs, &[&two.of_second]]),
        "their PERSON declares it still"
    );
    (two, own)
}

/// Whoever looks the patient up by their number, in an emergency too, gets their own
/// record alone.
#[tokio::test]
async fn a_record_taken_back_opens_for_nobody_at_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = taken_back(&svc, &db).await;
    assert_eq!(two.reached(&svc).await, [vec![own], vec![]]);
}

/// The first answer was right after all.
#[tokio::test]
async fn a_record_opens_at_once_when_the_same_patient_is_named_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = taken_back(&svc, &db).await;
    assert!(!two.reached(&svc).await[0].contains(&two.ehr));
    answers(&svc, &two, Some(&two.first))
        .await
        .expect("answered again");
    assert!(two.reached(&svc).await[0].contains(&two.ehr));
}

/// The Registry says that it is the first one's, whose `PERSON` needs no change for it.
#[tokio::test]
async fn a_record_taken_back_opens_when_the_registry_names_its_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = taken_back(&svc, &db).await;
    assert!(!two.reached(&svc).await[0].contains(&two.ehr));
    let theirs = states(&two.first, &["NAT-A"], &[&two.of_first, &two.doubtful]);
    receive(&svc, "announced", &[theirs]).await;
    applied(&svc).await;
    assert!(two.reached(&svc).await[0].contains(&two.ehr));
}

/// The Registry deletes the patient a person said it is not of: the record does not become
/// theirs by that.
#[tokio::test]
async fn a_record_taken_back_stays_shut_when_the_patient_named_is_deleted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = taken_back(&svc, &db).await;
    let gone = Notice::Deleted(Box::new(national(&two.first, &["NAT-A"])));
    receive(&svc, "deleted", &[gone]).await;
    assert!(!two.reached(&svc).await[0].contains(&two.ehr), "received");
    applied(&svc).await;
    assert!(!two.reached(&svc).await[0].contains(&two.ehr), "applied");
    let record = Box::pin(svc.record_in_doubt(two.ehr)).await.expect("read");
    assert_eq!(
        record.to_do,
        Some(ToDo::Open),
        "it still waits for a person"
    );
}

/// Dr D treats the patient of the wrong answer. Once it is taken back she is refused the
/// record, and a query of hers leaves it out.
#[tokio::test]
async fn who_treats_the_wrong_patient_is_refused_and_a_query_leaves_it_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&db.pool()),
    ))
    .await;
    let ([cardiology, _], [dr_d, _]) = two_wards(&svc).await;
    let pseudonym = Uuid::now_v7().to_string();
    let (patient, uid) = create(&svc, PartyKind::Person, &person("Mr E", &[]))
        .await
        .expect("the patient commits");
    let known = declaring(person("Mr E", &[]), &[(PIXM, &pseudonym)]);
    update_as_adt(&svc, (patient, &uid), &known).await;
    let cared = care_of(patient, cardiology, "2026-11-03", Some("2027-11-03"));
    relate_as_adt(&svc, &cared).await;
    let own = create_ehr_for_party(&svc, patient).await;
    let (doubtful, note) = ehr_of(&svc, &pseudonym, PIXM).await;
    sqlx::query("INSERT INTO party.pmir_identity (pix_id, person_id) VALUES ('pix-e', $1)")
        .bind(patient.0)
        .execute(&db.pool())
        .await
        .expect("the Registry knows Mr E");
    sqlx::query(
        "INSERT INTO party.pmir_question (id, namespace, value, state, holder_pix, patients, \
           without, since, stated, answer) \
         VALUES ($1, $2, $3, 'decided', 'pix-e', '{pix-e,pix-g}', '{pix-g}', now(), false, 'given')",
    )
    .bind(Uuid::now_v7())
    .bind(PIXM)
    .bind(&pseudonym)
    .execute(&db.pool())
    .await
    .expect("a person answered that it is Mr E's");

    let ward = policy(&json!({ "care_relationship_required": true }));
    let refused = Outcome::Refused(Refusal::NoCareRelationship);
    for (outcome, read, rows) in [(Outcome::Admit, true, 1), (refused, false, 0)] {
        svc.grants().refresh().await.expect("the copy reads");
        let asked = access(&svc, dr_d, ward.clone(), noon("2026-11-05"));
        let answer = decided(&svc, asked, doubtful, note).await;
        assert_eq!(answer, (outcome, read, rows), "Dr D");
        if read {
            withdraws(&svc, doubtful).await.expect("taken back");
        }
    }
    let theirs = svc
        .ehr_ids_for_person(&patient.to_string(), "demographic")
        .await
        .expect("the EHRs of Mr E");
    assert_eq!(theirs, [own], "a representative reaches his own alone");
}
