// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry took away while the store had lost its patient identifiers opens
//! no record after the refill (#8881). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's
//! handling to its capabilities: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::closed::{Closed, ClosedStep, StaysClosed};
use ferroehr::service::demographic::patient_numbers::PatientNumbersHealth;
use ferroehr::service::ehr_index::IndexError;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::versioning::committer::with_committer;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator;
use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::NATIONAL;
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, unrecorded};
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, reopened};
use crate::pmir_read_back::{check, held, read_all};
use crate::pmir_refusals::{national, receive};
use crate::pmir_registry::{registry, searched};
use crate::pmir_subscription::created;

/// A store the feed has written to, and its two patients.
struct Fed {
    db: testkit::TestDb,
    svc: FerroEhrService,
    two: Shared,
}

impl Fed {
    /// The first patient has NAT-A and NAT-N, the second one NAT-B.
    async fn new() -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let two = Shared::new(&svc).await;
        receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
        applied(&svc).await;
        receive(&svc, "second", &two.second(&["NAT-B"])).await;
        applied(&svc).await;
        Self { db, svc, two }
    }

    async fn run(&self, statement: &'static str) {
        sqlx::query(statement)
            .execute(&self.db.pool())
            .await
            .expect("the statement runs");
    }

    /// Empties the table as a refill by an earlier release candidate does.
    async fn loses_the_numbers(&self) {
        self.run("DELETE FROM party.binding_patient_identifier")
            .await;
    }

    async fn refills(&self) {
        self.svc
            .refill_binding(Duration::ZERO)
            .await
            .expect("the refill runs");
    }

    /// Asks the Registry about each closed `PERSON` that is due; what came of them, the
    /// opened ones first.
    async fn asks(&self) -> Vec<ClosedStep> {
        let registry = registry().await;
        let mut steps = Vec::new();
        loop {
            let step = Box::pin(self.svc.pmir_ask_closed_next(&registry.subscription))
                .await
                .expect("the Registry answers");
            if step == ClosedStep::Idle {
                steps.sort_by_key(|step| *step != ClosedStep::Opened);
                return steps;
            }
            steps.push(step);
        }
    }

    /// Ten minutes after each `PERSON` was asked about.
    async fn later(&self) {
        self.run("UPDATE party.pmir_closed_number SET asked_at = now() - interval '10 minutes 1 second' WHERE asked_at IS NOT NULL")
            .await;
    }

    /// What `number` finds; `None` while the store cannot say whose it is.
    async fn finds(&self, number: &str) -> Option<Vec<EhrId>> {
        match self
            .svc
            .patient_ehrs(&SubjectRef::person(number, NATIONAL))
            .await
        {
            Ok(found) => Some(found),
            Err(IndexError::NumberUnsure) => None,
            Err(error) => panic!("the look-up fails: {error}"),
        }
    }

    async fn listed(&self) -> Closed {
        with_committer(Some(operator()), self.svc.pmir_refused())
            .await
            .expect("the list reads")
            .closed_numbers
    }

    async fn opens(&self, person: Uuid, reason: &str) -> Result<Uuid, ServiceError> {
        with_committer(Some(operator()), self.svc.pmir_open_numbers(person, reason))
            .await
            .map(|opened| opened.person)
    }

    /// The `PERSON` the feed ties the first patient to.
    async fn first_person(&self) -> Uuid {
        sqlx::query_scalar("SELECT person_id FROM party.pmir_identity WHERE pix_id = $1")
            .bind(&self.two.first.0)
            .fetch_one(&self.db.pool())
            .await
            .expect("the tie")
    }

    /// The EHR id and the pseudonym find the first patient's record whatever its numbers do.
    async fn is_reached_without_a_number(&self) {
        let (_, pseudonym, ehr) = &self.two.first;
        let found = self
            .svc
            .ehr_ids_for_person(pseudonym, CLINICAL)
            .await
            .expect("the record subject resolves");
        assert_eq!(found, [*ehr], "the pseudonym finds the record");
        assert!(
            self.svc.ehr_read(*ehr).await.is_ok(),
            "the EHR id finds the record"
        );
    }
}

#[tokio::test]
async fn a_refill_of_a_whole_store_closes_nobody() {
    let fed = Fed::new().await;
    fed.refills().await;
    assert_eq!(fed.finds("NAT-N").await, Some(vec![fed.two.first.2]));
    assert_eq!(fed.listed().await, Closed::default());
}

/// Nothing changed meanwhile: each patient is closed until the Registry was asked, and the
/// record is reached without a number all the time.
#[tokio::test]
async fn a_patient_is_found_again_once_the_registry_gives_them_their_numbers() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    assert_eq!(fed.finds("NAT-A").await, None, "the first is closed");
    assert_eq!(fed.finds("NAT-B").await, None, "the second is closed");
    assert_eq!(fed.finds("NAT-X").await, Some(Vec::new()), "nobody's");
    assert_eq!(fed.listed().await.to_ask, 2);
    fed.is_reached_without_a_number().await;

    assert_eq!(fed.asks().await, [ClosedStep::Opened, ClosedStep::Opened]);
    assert_eq!(fed.finds("NAT-A").await, Some(vec![fed.two.first.2]));
    assert_eq!(fed.finds("NAT-N").await, Some(vec![fed.two.first.2]));
    assert_eq!(fed.finds("NAT-B").await, Some(vec![fed.two.second.2]));
}

/// The Registry moves NAT-N to a patient without a record while the rows are missing. The
/// body keeps it, and the refill does not open the old patient's record by it, whether the
/// message was applied or only received.
async fn moved_meanwhile(apply: bool) {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let other = crate::pmir_apart::unknown();
    let [first] = fed.two.first(&["NAT-A"]);
    receive(&fed.svc, "moved", &[first, unrecorded(&other, &["NAT-N"])]).await;
    if apply {
        applied(&fed.svc).await;
    }
    fed.refills().await;
    assert_eq!(fed.finds("NAT-N").await, None, "closed by the refill");
    assert_eq!(
        fed.asks().await,
        [
            ClosedStep::Opened,
            ClosedStep::Stays(StaysClosed::AnotherPatient)
        ],
        "the second patient alone is opened"
    );
    assert_ne!(
        fed.finds("NAT-N").await,
        Some(vec![fed.two.first.2]),
        "it is the other one's"
    );
    fed.is_reached_without_a_number().await;

    if !apply {
        applied(&fed.svc).await;
    }
    let registry = registry().await;
    Mock::given(method("POST"))
        .and(path("/fhir/Subscription"))
        .respond_with(created(&registry.server))
        .mount(&registry.server)
        .await;
    check(&fed.svc, &registry.subscription).await;
    let _active = held(&registry.server, "active", false).await;
    check(&fed.svc, &registry.subscription).await;
    read_all(&fed.svc, &registry.subscription).await;
    while crate::pmir_registry::apply_next(&fed.svc)
        .await
        .expect("the store answers")
        .is_some()
    {}
    fed.later().await;
    assert_eq!(
        fed.asks().await,
        [ClosedStep::Opened],
        "the reading back took the number out of the PERSON"
    );
    let own = fed.finds("NAT-A").await;
    assert_eq!(own, Some(vec![fed.two.first.2]), "their own number");
    let moved = fed.finds("NAT-N").await;
    assert_eq!(moved, Some(Vec::new()), "the other one has no record");
}

#[tokio::test]
async fn a_number_moved_by_an_applied_message_does_not_come_back() {
    Box::pin(moved_meanwhile(true)).await;
}

/// A commit during the loss writes back the rows of its own `PERSON`, the number taken away
/// among them, so a row that is there proves nothing while another one is missing.
#[tokio::test]
async fn a_patient_committed_meanwhile_is_closed_with_the_others() {
    let fed = Fed::new().await;
    fed.run(
        "DELETE FROM party.binding_patient_identifier b \
          USING party.binding_patient_identifier n \
          WHERE n.holder_id = b.holder_id AND n.value = 'NAT-B'",
    )
    .await;
    fed.refills().await;
    assert_eq!(fed.finds("NAT-A").await, None, "its rows were there");
    assert_eq!(fed.finds("NAT-B").await, None, "its rows were missing");
    assert_eq!(fed.listed().await.to_ask, 2);
}

#[tokio::test]
async fn a_number_moved_by_a_received_message_does_not_come_back() {
    Box::pin(moved_meanwhile(false)).await;
}

/// A delete leaves no trace of whose `PERSON` it was. Its number opens the record again
/// only while the Registry gives it to nobody else.
#[tokio::test]
async fn a_patient_deleted_meanwhile_stays_closed_while_another_one_has_the_number() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let gone = Notice::Deleted(Box::new(national(&fed.two.first.0, &[])));
    let other = crate::pmir_apart::unknown();
    receive(&fed.svc, "gone", &[gone]).await;
    applied(&fed.svc).await;
    receive(&fed.svc, "given", &[unrecorded(&other, &["NAT-N"])]).await;
    applied(&fed.svc).await;
    fed.refills().await;
    assert_eq!(
        fed.asks().await,
        [
            ClosedStep::Opened,
            ClosedStep::Stays(StaysClosed::AnotherPatient)
        ]
    );
    assert_eq!(fed.finds("NAT-N").await, None);

    receive(&fed.svc, "taken", &[unrecorded(&other, &[])]).await;
    fed.later().await;
    assert_eq!(fed.asks().await, [ClosedStep::Opened], "nobody else has it");
}

/// The Registry does not answer for good: the list says what to check, and an operator who
/// did opens the numbers by hand, with a reason, once the Registry was asked.
#[tokio::test]
async fn an_operator_opens_what_the_registry_leaves_closed() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;
    let early = fed.opens(person, "checked at the index").await;
    assert!(
        matches!(early, Err(ServiceError::Conflict(_))),
        "the Registry was not asked yet: {early:?}"
    );

    searched(Some(ResponseTemplate::new(403)));
    let registry = registry().await;
    for _ in 0..2 {
        Box::pin(fed.svc.pmir_ask_closed_next(&registry.subscription))
            .await
            .expect_err("the Registry refuses");
    }
    assert_eq!(fed.asks().await, [], "nobody is asked about again at once");
    searched(None);

    let listed = fed.listed().await;
    assert_eq!(listed.to_ask, 0);
    let first = listed
        .stay_closed
        .iter()
        .find(|closed| closed.person == person)
        .expect("the first patient is listed");
    assert_eq!(first.answer, StaysClosed::NoAnswer);
    assert_eq!(first.patients, std::slice::from_ref(&fed.two.first.0));
    assert!(first.to_check.contains("nobody else"), "{first:?}");

    let unsaid = fed.opens(person, " ").await;
    assert!(
        matches!(unsaid, Err(ServiceError::BadRequest(_))),
        "a reason is needed: {unsaid:?}"
    );
    assert_eq!(fed.finds("NAT-A").await, None);
    assert_eq!(
        fed.opens(person, "checked at the index").await.ok(),
        Some(person)
    );
    assert_eq!(fed.finds("NAT-A").await, Some(vec![fed.two.first.2]));
    assert_eq!(fed.finds("NAT-B").await, None, "the other one stays closed");
    let again = fed.opens(person, "checked at the index").await;
    assert!(matches!(again, Err(ServiceError::NotFound(_))), "{again:?}");
}

/// The health page says that patients are not found, from the loss to the last answer.
#[tokio::test]
async fn the_health_page_tells_it_until_everybody_is_found() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let svc = Arc::new(reopened(&fed.db).await);
    let health = PatientNumbersHealth::of(&svc).expect("a patient template is mapped");
    assert_eq!(health.check().await.state(), State::Up, "nobody looked yet");
    assert!(svc.look_for_lost_numbers().await.expect("the store reads"));
    let told = health.check().await;
    assert_eq!(told.state(), State::Degraded);
    assert!(
        told.detail()
            .is_some_and(|detail| detail.contains("ferroehr party-binding refill")),
        "{told:?}"
    );

    fed.refills().await;
    assert!(!svc.look_for_lost_numbers().await.expect("the store reads"));
    let told = health.check().await;
    assert_eq!(told.state(), State::Degraded, "closed");
    assert!(
        told.detail()
            .is_some_and(|detail| detail.contains("closed_numbers"))
    );
    fed.asks().await;
    assert_eq!(health.check().await.state(), State::Up);
}
