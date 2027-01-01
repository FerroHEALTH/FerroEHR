// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PERSON` the identity feed makes for a patient with a pseudonym of the
//! clinical domain (#8337), and the pseudonyms it declares through a merge and
//! its undoing. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: the rules are our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, identifier, patient, replica, sorted};
use crate::pmir_no_holder::applied;
use crate::pmir_refusals::{
    CLIENT, FEED, OTHER, apply, fhir_patient, merged, message, receive, refused, sender, trc,
};
use crate::policy_fixtures::{care_writer, create, granted};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::config::IdentifierDomain;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::ehr_index::types::SubjectRef;

/// One replica over `db` whose patient index hands out the pseudonyms of
/// [`CLINICAL`], with the type of the national domain named.
pub(crate) async fn consumer(db: &testkit::TestDb) -> FerroEhrService {
    let svc = reopened(db).await;
    granted(&svc, CLIENT, &[care_writer()]).await;
    svc
}

/// [`consumer`] over a store whose grants stand already.
pub(crate) async fn reopened(db: &testkit::TestDb) -> FerroEhrService {
    let index =
        match crate::ehr_index_ihe::service(db, "https://pix.example/fhir").ehr_index_provider() {
            EhrIndexProvider::Ihe(source) => EhrIndexProvider::Ihe(Arc::clone(source)),
            other => panic!("an IHE provider, not {}", other.name()),
        };
    replica(db, index)
        .await
        .with_pmir_identifier_domains(&[IdentifierDomain {
            system: NATIONAL.to_owned(),
            identifier_type: "NI".to_owned(),
        }])
}

/// One patient as the index knows them, with the EHR their pseudonym names.
pub(crate) struct Patient {
    pub(crate) pix: String,
    pub(crate) pseudonym: String,
    pub(crate) ehr: EhrId,
}

impl Patient {
    pub(crate) async fn registered(svc: &FerroEhrService) -> Self {
        let pseudonym = Uuid::now_v7().to_string();
        Self {
            pix: Uuid::now_v7().to_string(),
            ehr: create_ehr_subject(svc, &SubjectRef::person(&pseudonym, CLINICAL)).await,
            pseudonym,
        }
    }
}

/// The Registry stating that the identity `pix` carries `nationals` and
/// `pseudonyms`.
pub(crate) fn states(pix: &str, nationals: &[&str], pseudonyms: &[&str]) -> Notice {
    let identifiers: Vec<(&str, &str)> = nationals
        .iter()
        .map(|value| (NATIONAL, *value))
        .chain(pseudonyms.iter().map(|value| (CLINICAL, *value)))
        .collect();
    Notice::Updated(Box::new(fhir_patient(pix, &identifiers)))
}

/// The pseudonyms each `PERSON` declares, in the order it declares them.
pub(crate) async fn declared(db: &testkit::TestDb) -> Vec<Vec<String>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT holder_id, subject_id FROM party.binding_record_subject \
         ORDER BY holder_id, ordinal",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the record subjects read");
    let mut persons: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
    for (holder, subject) in rows {
        persons.entry(holder).or_default().push(subject);
    }
    let mut persons: Vec<Vec<String>> = persons.into_values().collect();
    persons.sort();
    persons
}

/// How many versions of a `PERSON` the store holds.
pub(crate) async fn versions(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.version WHERE kind = 'PERSON'")
        .fetch_one(&db.pool())
        .await
        .expect("the versions count")
}

/// `persons` in the order [`declared`] answers them.
pub(crate) fn expected(persons: &[&[&str]]) -> Vec<Vec<String>> {
    let mut persons: Vec<Vec<String>> = persons
        .iter()
        .map(|person| person.iter().map(|id| (*id).to_owned()).collect())
        .collect();
    persons.sort();
    persons
}

#[tokio::test]
async fn a_patient_with_a_pseudonym_gets_one_person_however_often_it_is_announced() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let notice = || [states(&a.pix, &["NAT-A"], &[&a.pseudonym])];
    receive(&svc, "first", &notice()).await;
    applied(&svc).await;
    assert_eq!(declared(&db).await, expected(&[&[&a.pseudonym]]));
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [a.ehr]);
    assert_eq!(versions(&db).await, 1);

    let again = svc
        .pmir_receive(
            &sender(),
            Some("application/fhir+json"),
            &message("first", &notice()),
            FEED,
        )
        .await
        .expect("the redelivery is acknowledged");
    assert!(!again.stored, "one message is stored once");
    assert_eq!(apply(&svc).await, None);
    receive(&svc, "second", &notice()).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 1, "nothing new is written");
}

#[tokio::test]
async fn a_patient_without_a_pseudonym_of_the_domain_gets_no_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let elsewhere = Uuid::now_v7().to_string();
    let pix = Uuid::now_v7().to_string();
    let notices = [
        states(&pix, &["NAT-A"], &[]),
        Notice::Updated(Box::new(fhir_patient(
            &Uuid::now_v7().to_string(),
            &[(NATIONAL, "NAT-B"), (OTHER, &elsewhere)],
        ))),
    ];
    receive(&svc, "none", &notices).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 0);
}

#[tokio::test]
async fn a_merge_before_there_is_a_person_is_undone_into_two() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let b = Patient::registered(&svc).await;
    let merge = [
        Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
        states(&b.pix, &["NAT-A", "NAT-B"], &[&b.pseudonym, &a.pseudonym]),
    ];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    assert_eq!(
        declared(&db).await,
        expected(&[&[&b.pseudonym, &a.pseudonym]])
    );
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-B").await,
        sorted(vec![a.ehr, b.ehr])
    );

    let undo = [
        states(&a.pix, &["NAT-A"], &[&a.pseudonym]),
        states(&b.pix, &["NAT-B"], &[&b.pseudonym]),
    ];
    receive(&svc, "undo", &undo).await;
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-B").await,
        [b.ehr],
        "from receipt the survivor no longer reaches the other record"
    );
    applied(&svc).await;
    assert_eq!(
        declared(&db).await,
        expected(&[&[&a.pseudonym], &[&b.pseudonym]])
    );
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [a.ehr]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, [b.ehr]);
}

#[tokio::test]
async fn two_persons_the_feed_made_are_merged_and_come_apart_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let b = Patient::registered(&svc).await;
    let apart = || {
        [
            states(&a.pix, &["NAT-A"], &[&a.pseudonym]),
            states(&b.pix, &["NAT-B"], &[&b.pseudonym]),
        ]
    };
    receive(&svc, "made", &apart()).await;
    applied(&svc).await;
    let two = expected(&[&[&a.pseudonym], &[&b.pseudonym]]);
    assert_eq!(declared(&db).await, two);

    let merge = [
        Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
        states(&b.pix, &["NAT-A", "NAT-B"], &[&b.pseudonym, &a.pseudonym]),
    ];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    assert_eq!(
        declared(&db).await,
        expected(&[&[&b.pseudonym, &a.pseudonym]])
    );
    receive(&svc, "undo", &apart()).await;
    applied(&svc).await;
    assert_eq!(declared(&db).await, two);
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [a.ehr]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, [b.ehr]);
}

/// The survivor has a pseudonym and no `PERSON` yet when the merge arrives: its
/// `PERSON` is made first, so the merge has one to give the other's to.
#[tokio::test]
async fn a_survivor_without_a_person_gets_one_with_the_merge() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let b = Patient::registered(&svc).await;
    receive(&svc, "made", &[states(&a.pix, &["NAT-A"], &[&a.pseudonym])]).await;
    applied(&svc).await;
    let merge = [
        Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
        states(&b.pix, &["NAT-A", "NAT-B"], &[&b.pseudonym, &a.pseudonym]),
    ];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    assert_eq!(
        declared(&db).await,
        expected(&[&[&b.pseudonym, &a.pseudonym]])
    );
    let undo = [
        states(&a.pix, &["NAT-A"], &[&a.pseudonym]),
        states(&b.pix, &["NAT-B"], &[&b.pseudonym]),
    ];
    receive(&svc, "undo", &undo).await;
    applied(&svc).await;
    assert_eq!(
        declared(&db).await,
        expected(&[&[&a.pseudonym], &[&b.pseudonym]])
    );
}

#[tokio::test]
async fn a_pseudonym_of_another_person_refuses_the_message_and_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let b = Patient::registered(&svc).await;
    let made = [
        states(&a.pix, &["NAT-A"], &[&a.pseudonym]),
        states(&b.pix, &["NAT-B"], &[&b.pseudonym]),
    ];
    receive(&svc, "made", &made).await;
    applied(&svc).await;
    let two = declared(&db).await;

    let unknown = Uuid::now_v7().to_string();
    for (id, notice) in [
        ("unknown", states(&unknown, &["NAT-C"], &[&a.pseudonym])),
        (
            "known",
            states(&b.pix, &["NAT-B"], &[&b.pseudonym, &a.pseudonym]),
        ),
    ] {
        receive(&svc, id, &[notice]).await;
        assert_eq!(apply(&svc).await, Some(refused(id, Refusal::PseudonymHeld)));
    }
    assert_eq!(declared(&db).await, two);
    assert_eq!(versions(&db).await, 2);
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [a.ehr]);
}

/// A `PERSON` somebody wrote for the patient takes the pseudonym, and one that
/// declares another pseudonym of the domain is not taken for the patient's.
#[tokio::test]
async fn a_person_written_by_hand_takes_the_pseudonym_it_lacks() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    let b = Patient::registered(&svc).await;
    for (name, national, subjects) in [
        ("A", "NAT-A", vec![]),
        ("B", "NAT-B", vec![identifier(CLINICAL, &b.pseudonym, "PI")]),
    ] {
        let body = patient(name, &[identifier(NATIONAL, national, "NI")], &subjects);
        create(&svc, PartyKind::Person, &body)
            .await
            .expect("the PERSON commits");
    }
    receive(&svc, "a", &[states(&a.pix, &["NAT-A"], &[&a.pseudonym])]).await;
    applied(&svc).await;
    let two = expected(&[&[&a.pseudonym], &[&b.pseudonym]]);
    assert_eq!(declared(&db).await, two);
    assert_eq!(
        versions(&db).await,
        3,
        "one more version and no PERSON more"
    );

    let other = Uuid::now_v7().to_string();
    receive(&svc, "b", &[states(&b.pix, &["NAT-B"], &[&other])]).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("b", Refusal::PseudonymHeld))
    );
    assert_eq!(declared(&db).await, two);
}

#[tokio::test]
async fn an_identifier_of_the_domain_that_is_no_pseudonym_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pix = Uuid::now_v7().to_string();
    receive(&svc, "number", &[states(&pix, &["NAT-A"], &["12345"])]).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("number", Refusal::NotPseudonymous))
    );
    assert_eq!(versions(&db).await, 0);
}
