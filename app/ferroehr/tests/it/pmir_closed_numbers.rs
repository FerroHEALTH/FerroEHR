// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry took away while the store had lost its patient identifiers opens
//! no record after the refill (#8881). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's
//! handling to its capabilities: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::BindingMapping;
use ferroehr::party_binding::store::lost::MissingNumbers;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::closed::{Closed, ClosedStep, RegistryAnswer};
use ferroehr::service::demographic::patient_numbers::PatientNumbersHealth;
use ferroehr::service::demographic::types::PartyKind;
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
use crate::fixtures::create_ehr_subject;
use crate::patient_index::{NATIONAL, PATIENT, identifier, patient};
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, unrecorded};
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, reopened, states};
use crate::pmir_read_back::{check, held, read_all};
use crate::pmir_refusals::{national, receive};
use crate::pmir_registry::{Registry, decided, registry, searched};
use crate::pmir_subscription::created;
use crate::policy_fixtures::create;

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
            if step.is_empty() {
                steps.sort_by_key(|step| *step != ClosedStep::Opened);
                return steps;
            }
            steps.extend(step);
        }
    }

    /// Ten minutes after each `PERSON` was asked about.
    async fn later(&self) {
        self.after("10 minutes 1 second").await;
    }

    /// `time` after each `PERSON` was asked about.
    async fn after(&self, time: &str) {
        sqlx::query(
            "UPDATE party.pmir_closed_number SET asked_at = now() - $1::text::interval \
              WHERE asked_at IS NOT NULL",
        )
        .bind(time)
        .execute(&self.db.pool())
        .await
        .expect("the time passes");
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

    /// Opens the numbers of `person` by hand where `registry` is configured; what it said.
    async fn opens(
        &self,
        person: Uuid,
        reason: &str,
        registry: Option<&Registry>,
    ) -> Result<Option<RegistryAnswer>, ServiceError> {
        let opened = self.svc.pmir_open_numbers(
            person,
            reason,
            registry.map(|registry| &registry.subscription),
        );
        with_committer(Some(operator()), opened)
            .await
            .map(|opened| opened.answer)
    }

    /// What the store keeps of `person`, whose numbers were opened by hand: whether the
    /// Registry was asked, and its answer.
    async fn kept(&self, person: Uuid) -> (bool, Option<String>) {
        sqlx::query_as(
            "SELECT asked_at IS NOT NULL, answer FROM party.pmir_closed_number \
              WHERE person_id = $1 AND opened_by IS NOT NULL AND reason IS NOT NULL",
        )
        .bind(person)
        .fetch_one(&self.db.pool())
        .await
        .expect("the record of the opening")
    }

    /// A patient registered here with `number`, whom no message names, and their record.
    async fn untied(&self, number: &str) -> EhrId {
        let pseudonym = crate::pmir_apart::unknown();
        let ehr = create_ehr_subject(&self.svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;
        let numbers = [identifier(NATIONAL, number, "NI")];
        let subjects = [identifier(CLINICAL, &pseudonym, "PI")];
        create(
            &self.svc,
            PartyKind::Person,
            &patient("Untied", &numbers, &subjects),
        )
        .await
        .expect("the patient commits");
        ehr
    }

    /// Why the store misses numbers, as a start sees it.
    async fn misses(&self) -> Option<MissingNumbers> {
        self.svc
            .look_for_missing_numbers()
            .await
            .expect("the store reads")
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
            ClosedStep::Stays(RegistryAnswer::AnotherPatient)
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
            ClosedStep::Stays(RegistryAnswer::AnotherPatient)
        ]
    );
    assert_eq!(fed.finds("NAT-N").await, None);

    receive(&fed.svc, "taken", &[unrecorded(&other, &[])]).await;
    fed.later().await;
    assert_eq!(fed.asks().await, [ClosedStep::Opened], "nobody else has it");
}

/// The Registry does not answer for good: the list says what to check, and an operator who
/// did opens the numbers by hand, with a reason.
#[tokio::test]
async fn an_operator_opens_what_the_registry_leaves_closed() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;

    searched(Some(ResponseTemplate::new(403)));
    let registry = registry().await;
    Box::pin(fed.svc.pmir_ask_closed_next(&registry.subscription))
        .await
        .expect_err("the Registry refuses");
    assert_eq!(fed.asks().await, [], "nobody is asked about again at once");
    searched(None);

    let listed = fed.listed().await;
    assert_eq!(listed.to_ask, 0);
    let first = listed
        .stay_closed
        .iter()
        .find(|closed| closed.person == person)
        .expect("the first patient is listed");
    assert_eq!(first.answer, RegistryAnswer::NoAnswer);
    assert_eq!(first.patients, std::slice::from_ref(&fed.two.first.0));
    assert!(first.to_check.contains("nobody else"), "{first:?}");

    let unsaid = fed.opens(person, " ", None).await;
    assert!(
        matches!(unsaid, Err(ServiceError::BadRequest(_))),
        "a reason is needed: {unsaid:?}"
    );
    assert_eq!(fed.finds("NAT-A").await, None);
    assert_eq!(
        fed.opens(person, "checked at the index", None).await.ok(),
        Some(Some(RegistryAnswer::NoAnswer)),
        "what the Registry said last"
    );
    assert_eq!(fed.finds("NAT-A").await, Some(vec![fed.two.first.2]));
    assert_eq!(fed.finds("NAT-B").await, None, "the other one stays closed");
    let again = fed.opens(person, "checked at the index", None).await;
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
    let missing = svc
        .look_for_missing_numbers()
        .await
        .expect("the store reads");
    assert_eq!(missing, Some(MissingNumbers::Lost));
    let told = health.check().await;
    assert_eq!(told.state(), State::Degraded);
    assert!(
        told.detail()
            .is_some_and(|detail| detail.contains("ferroehr party-binding refill")),
        "{told:?}"
    );

    fed.refills().await;
    let missing = svc
        .look_for_missing_numbers()
        .await
        .expect("the store reads");
    assert_eq!(missing, None);
    let told = health.check().await;
    assert_eq!(told.state(), State::Degraded, "closed");
    assert!(
        told.detail()
            .is_some_and(|detail| detail.contains("closed_numbers"))
    );
    fed.asks().await;
    assert_eq!(health.check().await.state(), State::Up);
}

/// The feed was switched on over older records, so a patient nobody announced is normal.
/// One sole patient of the Registry has each number of them, and no message took any away.
#[tokio::test]
async fn a_patient_the_feed_has_not_tied_yet_is_opened() {
    let fed = Fed::new().await;
    let ehr = fed.untied("NAT-U").await;
    decided(&[states(&crate::pmir_apart::unknown(), &["NAT-U"], &[])]);
    fed.loses_the_numbers().await;
    fed.refills().await;
    assert_eq!(fed.finds("NAT-U").await, None, "closed with the others");
    assert_eq!(fed.asks().await, [ClosedStep::Opened; 3]);
    assert_eq!(fed.finds("NAT-U").await, Some(vec![ehr]));
}

/// A message names the patient who has the number now, so it can have been given to them
/// while the rows were missing, and the record is not opened by it.
#[tokio::test]
async fn an_untied_patient_stays_closed_when_the_feed_named_who_has_the_number() {
    let fed = Fed::new().await;
    fed.untied("NAT-U").await;
    fed.loses_the_numbers().await;
    let other = crate::pmir_apart::unknown();
    receive(&fed.svc, "given", &[unrecorded(&other, &["NAT-U"])]).await;
    fed.refills().await;
    assert_eq!(
        fed.asks().await,
        [
            ClosedStep::Opened,
            ClosedStep::Opened,
            ClosedStep::Stays(RegistryAnswer::AnotherPatient)
        ]
    );
    assert_eq!(fed.finds("NAT-U").await, None);
}

/// Two patients of the Registry have one number each of a `PERSON` nobody tied.
#[tokio::test]
async fn an_untied_patient_stays_closed_when_two_have_the_numbers() {
    let fed = Fed::new().await;
    let pseudonym = crate::pmir_apart::unknown();
    let numbers = ["NAT-U", "NAT-V"].map(|number| identifier(NATIONAL, number, "NI"));
    let subjects = [identifier(CLINICAL, &pseudonym, "PI")];
    create(
        &fed.svc,
        PartyKind::Person,
        &patient("Untied", &numbers, &subjects),
    )
    .await
    .expect("the patient commits");
    decided(&[
        states(&crate::pmir_apart::unknown(), &["NAT-U"], &[]),
        states(&crate::pmir_apart::unknown(), &["NAT-V"], &[]),
    ]);
    fed.loses_the_numbers().await;
    fed.refills().await;
    assert_eq!(
        fed.asks().await.last(),
        Some(&ClosedStep::Stays(RegistryAnswer::AnotherPatient))
    );
    assert_eq!(fed.finds("NAT-V").await, None);
}

/// An operator does not wait for the turn of a `PERSON`: the Registry is asked at once, and
/// the record says what it answered.
#[tokio::test]
async fn by_hand_the_registry_is_asked_at_once() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;
    let registry = registry().await;
    let opened = fed.opens(person, "on the ward", Some(&registry)).await;
    assert_eq!(opened.ok(), Some(Some(RegistryAnswer::ThePatient)));
    assert_eq!(fed.finds("NAT-A").await, Some(vec![fed.two.first.2]));
    let kept = fed.kept(person).await;
    assert_eq!(kept, (true, Some("the-patient".to_owned())));
}

/// Nobody answers: the patient index is down, or `[pix]` was taken out. The reason opens
/// the numbers, and the record tells the two apart.
#[tokio::test]
async fn by_hand_the_reason_opens_when_no_answer_comes() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;
    searched(Some(ResponseTemplate::new(503)));
    let registry = registry().await;
    let opened = fed
        .opens(person, "the index is down", Some(&registry))
        .await;
    searched(None);
    assert_eq!(opened.ok(), Some(Some(RegistryAnswer::NoAnswer)));
    assert_eq!(fed.finds("NAT-A").await, Some(vec![fed.two.first.2]));
    let kept = fed.kept(person).await;
    assert_eq!(kept, (true, Some("no-answer".to_owned())));

    let second: Uuid = sqlx::query_scalar(
        "SELECT person_id FROM party.pmir_closed_number WHERE opened_at IS NULL",
    )
    .fetch_one(&fed.db.pool())
    .await
    .expect("the other one is closed");
    let opened = fed.opens(second, "there is no index any more", None).await;
    assert_eq!(opened.ok(), Some(None));
    assert_eq!(fed.finds("NAT-B").await, Some(vec![fed.two.second.2]));
    assert_eq!(fed.kept(second).await, (false, None));
    assert_eq!(fed.listed().await, Closed::default());
}

/// The Registry gives the number to somebody else: the operator is told so first, and what
/// they checked then opens it.
#[tokio::test]
async fn by_hand_a_number_of_another_patient_is_told_first() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let other = crate::pmir_apart::unknown();
    let [first] = fed.two.first(&["NAT-A"]);
    receive(&fed.svc, "moved", &[first, unrecorded(&other, &["NAT-N"])]).await;
    applied(&fed.svc).await;
    fed.refills().await;
    let person = fed.first_person().await;
    let registry = registry().await;
    let told = fed.opens(person, "on the ward", Some(&registry)).await;
    assert!(matches!(told, Err(ServiceError::Conflict(_))), "{told:?}");
    assert_eq!(fed.finds("NAT-N").await, None);
    let listed = fed.listed().await.stay_closed;
    assert_eq!(
        listed
            .iter()
            .map(|closed| closed.answer)
            .collect::<Vec<_>>(),
        [RegistryAnswer::AnotherPatient]
    );
    let opened = fed.opens(person, "taken out of it", Some(&registry)).await;
    assert_eq!(opened.ok(), Some(Some(RegistryAnswer::AnotherPatient)));
}

/// Each answer that leaves a `PERSON` closed doubles the wait before the next question, up
/// to a day, so those that stay closed do not load the Registry for ever.
#[tokio::test]
async fn one_that_stays_closed_is_asked_about_ever_less_often() {
    let fed = Fed::new().await;
    fed.untied("NAT-U").await;
    fed.loses_the_numbers().await;
    let other = crate::pmir_apart::unknown();
    receive(&fed.svc, "given", &[unrecorded(&other, &["NAT-U"])]).await;
    fed.refills().await;
    assert_eq!(fed.asks().await.len(), 3);
    let stays = [ClosedStep::Stays(RegistryAnswer::AnotherPatient)];
    fed.later().await;
    assert_eq!(fed.asks().await, stays, "ten minutes after the first");
    fed.later().await;
    assert_eq!(fed.asks().await, [], "not ten minutes after the second");
    fed.after("20 minutes 1 second").await;
    assert_eq!(fed.asks().await, stays, "twenty minutes after the second");
    fed.run("UPDATE party.pmir_closed_number SET answers = 1000")
        .await;
    fed.after("23 hours").await;
    assert_eq!(fed.asks().await, [], "not within the day");
    fed.after("1 day 1 second").await;
    assert_eq!(fed.asks().await, stays, "once a day");
}

/// What the feed would compare a message with is missing, so neither the applier nor those
/// who ask the Registry start.
#[tokio::test]
async fn a_start_on_a_store_that_lost_the_numbers_applies_nothing() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let Fed { db, two, .. } = fed;
    let svc = Arc::new(reopened(&db).await);
    receive(&svc, "waiting", &two.first(&["NAT-A"])).await;
    let missing = svc.look_for_missing_numbers().await;
    assert_eq!(
        missing.expect("the store reads"),
        Some(MissingNumbers::Lost)
    );
    let registry = registry().await;
    assert!(
        !svc.spawn_pmir_applier(Uuid::now_v7(), registry.subscription.clone()),
        "no applier"
    );
}

/// The mapping of a hospital that keeps the patients' numbers at another place of the
/// `PERSON`: here, that of their pseudonyms.
fn another_mapping() -> BindingMapping {
    BindingMapping::default()
        .with_patient(PATIENT, "/details[id2]/items[id36]")
        .expect("the path compiles")
}

/// A `PERSON` has a number under the changed mapping and had none before. Nothing was lost,
/// so nobody is closed, and no text says that a release lost them.
#[tokio::test]
async fn a_refill_after_a_change_of_the_patient_mapping_closes_nobody() {
    let mut fed = Fed::new().await;
    let pseudonym = crate::pmir_apart::unknown();
    let ehr = create_ehr_subject(&fed.svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;
    let without = patient("Without", &[], &[identifier(CLINICAL, &pseudonym, "PI")]);
    create(&fed.svc, PartyKind::Person, &without)
        .await
        .expect("the patient commits");
    assert_eq!(fed.misses().await, None, "a whole store");

    fed.svc = fed.svc.with_binding_mapping(another_mapping());
    assert_eq!(fed.misses().await, Some(MissingNumbers::MappingChanged));
    fed.refills().await;
    assert_eq!(fed.listed().await, Closed::default());
    assert_eq!(fed.misses().await, None, "after the refill");
    let found = fed
        .svc
        .patient_ehrs(&SubjectRef::person(&pseudonym, CLINICAL))
        .await
        .expect("the number resolves");
    assert_eq!(found, [ehr]);
}

/// The mapping changed in a store that had lost the rows of a patient the feed ties: what
/// it took away from them may stand in the `PERSON`, so they alone are closed.
#[tokio::test]
async fn a_tied_patient_without_rows_is_closed_after_a_change_of_the_mapping() {
    let mut fed = Fed::new().await;
    assert_eq!(fed.misses().await, None, "a whole store");
    fed.run(
        "DELETE FROM party.binding_patient_identifier b \
          USING party.binding_patient_identifier n \
          WHERE n.holder_id = b.holder_id AND n.value = 'NAT-B'",
    )
    .await;
    fed.svc = fed.svc.with_binding_mapping(another_mapping());
    fed.refills().await;
    assert_eq!(fed.listed().await.to_ask, 1);
}

/// A start that found every number does not hide what an older release loses afterwards.
#[tokio::test]
async fn a_loss_after_a_whole_start_closes_everybody() {
    let fed = Fed::new().await;
    assert_eq!(fed.misses().await, None, "a whole store");
    fed.loses_the_numbers().await;
    assert_eq!(fed.misses().await, Some(MissingNumbers::Lost));
    fed.refills().await;
    assert_eq!(fed.listed().await.to_ask, 2);
}

/// An old answer does not open anything by itself: the Registry is asked anew each time. It
/// had none at first and gives the numbers to the patient now.
#[tokio::test]
async fn by_hand_the_registry_is_asked_again_after_an_old_answer() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;
    let registry = registry().await;
    searched(Some(ResponseTemplate::new(403)));
    Box::pin(fed.svc.pmir_ask_closed_next(&registry.subscription))
        .await
        .expect_err("the Registry refuses");
    searched(None);
    let opened = fed.opens(person, "on the ward", Some(&registry)).await;
    assert_eq!(opened.ok(), Some(Some(RegistryAnswer::ThePatient)));
}

/// An operator who opens without the Registry's yes reads what to check all the same.
#[tokio::test]
async fn by_hand_what_to_check_is_told_without_an_answer() {
    let fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.refills().await;
    let person = fed.first_person().await;
    let opened = with_committer(
        Some(operator()),
        fed.svc.pmir_open_numbers(person, "there is no index", None),
    )
    .await
    .expect("the reason opens them");
    assert!(
        opened
            .to_check
            .is_some_and(|check| check.contains("nobody else")),
        "{opened:?}"
    );
}

/// A mapping that finds no number in any `PERSON` proves nothing about the store: started
/// and refilled without the patient template, a lost store is still a lost one.
#[tokio::test]
async fn a_loss_stays_a_loss_after_a_start_without_the_patient_template() {
    let mut fed = Fed::new().await;
    fed.loses_the_numbers().await;
    fed.svc = fed.svc.with_binding_mapping(BindingMapping::default());
    assert_eq!(fed.misses().await, None, "nobody is a patient");
    fed.refills().await;

    fed.svc = reopened(&fed.db).await;
    assert_eq!(fed.misses().await, Some(MissingNumbers::Lost));
    fed.refills().await;
    assert_eq!(fed.listed().await.to_ask, 2, "everybody is closed");
}

/// The same with a path that is in no `PERSON`.
#[tokio::test]
async fn a_loss_stays_a_loss_after_a_start_with_a_path_of_nobody() {
    let mut fed = Fed::new().await;
    fed.loses_the_numbers().await;
    let nowhere = BindingMapping::default()
        .with_patient(PATIENT, "/details[id2]/items[id99]")
        .expect("the path compiles");
    fed.svc = fed.svc.with_binding_mapping(nowhere);
    assert_eq!(fed.misses().await, None, "nobody has a number there");

    fed.svc = reopened(&fed.db).await;
    assert_eq!(fed.misses().await, Some(MissingNumbers::Lost));
}

/// A store that first started empty had nobody to lose, so a change of the mapping later is
/// one.
#[tokio::test]
async fn a_store_that_started_empty_tells_a_changed_mapping() {
    let db = testkit::db().await.expect("testkit database");
    let svc = reopened(&db).await;
    let empty = svc.look_for_missing_numbers().await;
    assert_eq!(empty.expect("the store reads"), None);
    let pseudonym = crate::pmir_apart::unknown();
    let without = patient("Without", &[], &[identifier(CLINICAL, &pseudonym, "PI")]);
    create(&svc, PartyKind::Person, &without)
        .await
        .expect("the patient commits");
    let svc = svc.with_binding_mapping(another_mapping());
    let missing = svc.look_for_missing_numbers().await;
    assert_eq!(
        missing.expect("the store reads"),
        Some(MissingNumbers::MappingChanged)
    );
}
