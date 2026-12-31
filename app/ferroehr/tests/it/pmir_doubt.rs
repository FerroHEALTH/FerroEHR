// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A pseudonym the Registry takes away from a patient (#8840), in the messages
//! FerroPIX sends once a steward takes two patients apart: while nobody knows whose
//! it is, the record under it opens by neither one's number, and it goes to the
//! patient the Registry names afterwards. PMIR 1.6.0 §2:3.93.4.1.3 leaves the
//! Consumer's handling to its capabilities: the rules are our own design.

use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::{merges, unknown};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, declared, expected, states, versions};
use crate::pmir_refusals::{receive, trc};
use crate::pmir_registry::decided;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::types::SubjectRef;

/// FerroPIX's extension of a `Patient` a pseudonym can be of.
const IN_QUESTION: &str = "https://ferropix.eu/fhir/StructureDefinition/pseudonym-in-question";

/// `notice` with the extension that says of `pseudonym` that its question is `state`.
fn in_question(notice: Notice, pseudonym: &str, state: &str) -> Notice {
    let Notice::Updated(patient) = notice else {
        panic!("an update")
    };
    let mut patient = serde_json::to_value(&*patient).expect("the Patient writes");
    patient["extension"] = json!([{ "url": IN_QUESTION, "extension": [
        { "url": "identifier", "valueIdentifier": { "system": CLINICAL, "value": pseudonym } },
        { "url": "state", "valueCode": state },
        { "url": "since", "valueDateTime": "2026-12-31T09:30:00Z" },
    ] }]);
    Notice::Updated(Box::new(
        serde_json::from_value(patient).expect("the Patient reads"),
    ))
}

/// Two patients the Registry held for one while the pseudonym `doubtful` was made,
/// each with the pseudonym it makes for them once they are apart.
struct Two {
    /// The Registry's id of the first, whose `PERSON` declares `doubtful`.
    first: String,
    /// The Registry's id of the second.
    second: String,
    doubtful: String,
    of_first: String,
    of_second: String,
    /// The record under `doubtful`.
    ehr: EhrId,
}

impl Two {
    /// The two, whom no message named yet, and the record under `doubtful`.
    async fn new(svc: &FerroEhrService) -> Self {
        let doubtful = unknown();
        Self {
            first: unknown(),
            second: unknown(),
            ehr: create_ehr_subject(svc, &SubjectRef::person(&doubtful, CLINICAL)).await,
            doubtful,
            of_first: unknown(),
            of_second: unknown(),
        }
    }

    /// The two as one person of the Registry, applied by `svc`.
    async fn as_one(svc: &FerroEhrService) -> Self {
        let two = Self::new(svc).await;
        let one = states(&two.first, &["NAT-A", "NAT-B"], &[&two.doubtful]);
        receive(svc, "one", &[one]).await;
        applied(svc).await;
        assert_eq!(two.reached(svc).await, [vec![two.ehr], vec![two.ehr]]);
        two
    }

    /// The first patient alone, with a pseudonym of their own.
    fn first_alone(&self) -> Notice {
        states(&self.first, &["NAT-A"], &[&self.of_first])
    }

    /// Each with their own pseudonym and the doubtful one at neither, whose question
    /// is `state`; `None` for a Registry that says nothing of it.
    fn at_neither(&self, state: Option<&str>) -> [Notice; 2] {
        [
            self.first_alone(),
            states(&self.second, &["NAT-B"], &[&self.of_second]),
        ]
        .map(|notice| match state {
            Some(state) => in_question(notice, &self.doubtful, state),
            None => notice,
        })
    }

    /// The message of the later answer "it is the second one's".
    fn the_seconds(&self) -> [Notice; 1] {
        [in_question(
            states(&self.second, &["NAT-B"], &[&self.of_second, &self.doubtful]),
            &self.doubtful,
            "this-patient",
        )]
    }

    /// The records the number of each of the two arrives at.
    async fn reached(&self, svc: &FerroEhrService) -> [Vec<EhrId>; 2] {
        [
            trc(svc, NATIONAL, "NAT-A").await,
            trc(svc, NATIONAL, "NAT-B").await,
        ]
    }

    /// Asserts that the message `apart` closes the doubtful record from its receipt and
    /// leaves each `PERSON` its patient's own pseudonym.
    async fn assert_closes(&self, svc: &FerroEhrService, db: &testkit::TestDb, apart: &[Notice]) {
        receive(svc, "apart", apart).await;
        assert_eq!(
            self.reached(svc).await,
            [vec![], vec![]],
            "closed from receipt"
        );
        applied(svc).await;
        assert_eq!(
            declared(db).await,
            expected(&[&[&self.of_first], &[&self.of_second]])
        );
        assert_eq!(self.reached(svc).await, [vec![], vec![]]);
    }

    /// Asserts that the doubtful record opens by the second one's number alone, and
    /// that each `PERSON` declares what is its patient's.
    async fn assert_the_seconds(&self, svc: &FerroEhrService, db: &testkit::TestDb) {
        assert_eq!(
            declared(db).await,
            expected(&[&[&self.of_first], &[&self.of_second, &self.doubtful]])
        );
        assert_eq!(self.reached(svc).await, [vec![], vec![self.ehr]]);
    }
}

#[tokio::test]
async fn a_pseudonym_in_question_opens_by_neither_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    two.assert_closes(&svc, &db, &two.at_neither(Some("open")))
        .await;
}

#[tokio::test]
async fn a_pseudonym_the_registry_leaves_out_without_a_word_opens_by_neither_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    two.assert_closes(&svc, &db, &two.at_neither(None)).await;
}

#[tokio::test]
async fn a_pseudonym_of_neither_patient_opens_by_neither_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    two.assert_closes(&svc, &db, &two.at_neither(Some("neither")))
        .await;
}

/// A question of the Registry's upgrade is about a pseudonym that stays until the answer.
#[tokio::test]
async fn a_pseudonym_in_question_that_its_patient_still_has_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let asked = [
        in_question(
            states(&two.first, &["NAT-A"], &[&two.doubtful]),
            &two.doubtful,
            "open",
        ),
        in_question(
            states(&two.second, &["NAT-B"], &[&two.of_second]),
            &two.doubtful,
            "open",
        ),
    ];
    receive(&svc, "asked", &asked).await;
    applied(&svc).await;

    assert_eq!(
        declared(&db).await,
        expected(&[&[&two.doubtful], &[&two.of_second]])
    );
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![]]);
}

#[tokio::test]
async fn a_pseudonym_goes_to_the_other_patient_in_the_message_that_takes_them_apart() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;

    let apart = [
        two.first_alone(),
        states(&two.second, &["NAT-B"], &[&two.doubtful]),
    ];
    receive(&svc, "apart", &apart).await;
    applied(&svc).await;

    assert_eq!(
        declared(&db).await,
        expected(&[&[&two.of_first], &[&two.doubtful]])
    );
    assert_eq!(two.reached(&svc).await, [vec![], vec![two.ehr]]);
}

#[tokio::test]
async fn a_later_answer_gives_the_pseudonym_to_the_patient_it_names() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    receive(&svc, "apart", &two.at_neither(Some("open"))).await;
    applied(&svc).await;

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;

    two.assert_the_seconds(&svc, &db).await;
}

#[tokio::test]
async fn an_answer_that_is_undone_closes_the_record_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    receive(&svc, "first", &two.at_neither(Some("open"))).await;
    applied(&svc).await;
    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;

    two.assert_closes(&svc, &db, &two.at_neither(Some("open")))
        .await;
}

/// The first patient's `PERSON` is the only one, since nobody had a pseudonym when
/// the Registry merged them.
#[tokio::test]
async fn an_undone_merge_with_a_pseudonym_in_doubt_is_applied() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::new(&svc).await;
    let merged = [
        merges(&two.second, &two.first),
        states(&two.first, &["NAT-A", "NAT-B"], &[&two.doubtful]),
    ];
    receive(&svc, "merged", &merged).await;
    applied(&svc).await;
    assert_eq!(two.reached(&svc).await, [vec![two.ehr], vec![two.ehr]]);

    two.assert_closes(&svc, &db, &two.at_neither(Some("open")))
        .await;
}

/// The answer arrives first, and the message that took the two apart after it.
#[tokio::test]
async fn an_answer_that_overtakes_the_parting_holds() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    decided(&two.at_neither(Some("open")));

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    two.assert_the_seconds(&svc, &db).await;

    receive(&svc, "apart", &two.at_neither(Some("open"))).await;
    decided(&two.the_seconds());
    applied(&svc).await;
    two.assert_the_seconds(&svc, &db).await;
}

#[tokio::test]
async fn a_parting_told_again_changes_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    receive(&svc, "apart", &two.at_neither(Some("open"))).await;
    applied(&svc).await;
    let written = versions(&db).await;

    let again = Uuid::now_v7().to_string();
    receive(&svc, &again, &two.at_neither(Some("open"))).await;
    applied(&svc).await;

    assert_eq!(versions(&db).await, written);
    assert_eq!(two.reached(&svc).await, [vec![], vec![]]);
}
