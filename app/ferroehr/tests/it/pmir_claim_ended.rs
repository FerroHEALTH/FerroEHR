// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A claim on a number ends by reading its patient back when the message that says so was
//! lost (#8879): only when the Registry answers, has the patient in use and knows the domain,
//! and states the number for them no more. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's
//! handling to its capabilities: our own design.

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::ask::{Asked, Round};
use ferroehr::service::demographic::identity_feed::end_claims::{Because, Ended, ToEnd};
use ferroehr::service::demographic::identity_feed::number::NotSettled;
use ferroehr::service::demographic::identity_feed::operator::{Decision, Settled};
use ferroehr::versioning::committer::with_committer;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use std::sync::{Mutex, PoisonError};
use wiremock::ResponseTemplate;

use crate::pmir_apart::{merges, opens, unknown};
use crate::pmir_ask::{answers_for, asked};
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, both, told, unrecorded};
use crate::pmir_operator::{list, operator, read_back};
use crate::pmir_person::consumer;
use crate::pmir_read_back::read_all;
use crate::pmir_refusals::{apply, merged, national, receive};
use crate::pmir_registry::{
    Registry, decided, domain_unknown, found, left_out, registry, searched, silent_about,
};

/// A patient with a record who has NAT-N, and one without a `PERSON` the Registry stated it
/// for as well.
struct Claimed {
    db: testkit::TestDb,
    svc: FerroEhrService,
    two: Shared,
    other: String,
    registry: Registry,
}

impl Claimed {
    async fn new() -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let two = Shared::new(&svc).await;
        let other = unknown();
        receive(&svc, "alone", &[unrecorded(&other, &["NAT-N"])]).await;
        applied(&svc).await;
        receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
        applied(&svc).await;
        let all = asked(&svc, &mut Round::default()).await;
        assert_eq!(
            all,
            Some(Asked::All),
            "the Registry answers about everybody"
        );
        let claimed = Self {
            db,
            svc,
            two,
            other,
            registry: registry().await,
        };
        claimed.assert_claimed("once asked").await;
        claimed
    }

    /// Everybody is to be read back.
    async fn begins(&self) {
        read_back(&self.svc).await;
        let begun = sqlx::query(
            "UPDATE party.pmir_feed SET reading_since = now(), stopped_since = NULL, \
               read_due = false, patients_read = 0",
        )
        .execute(&self.db.pool())
        .await
        .expect("the reading back begins");
        assert_eq!(begun.rows_affected(), 1, "there is one feed");
    }

    /// Everybody is read back, and what that finds is worked in.
    async fn reads_back(&self) {
        self.begins().await;
        read_all(&self.svc, &self.registry.subscription).await;
        while apply(&self.svc).await.is_some() {}
    }

    /// Everybody is read back, with `meanwhile` done after each search for NAT-N has come in and
    /// before it is answered; how many there were.
    async fn reads_back_while(&self, meanwhile: impl AsyncFn()) -> usize {
        self.begins().await;
        let (asks, mut asked_now) = tokio::sync::mpsc::unbounded_channel();
        let (lets_go, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        answers_for(&self.registry, "NAT-N", move |request| {
            let _told = asks.send(());
            let _let_go = held.lock().unwrap_or_else(PoisonError::into_inner).recv();
            found(&request.body)
        })
        .await;
        let mut reading = std::pin::pin!(read_all(&self.svc, &self.registry.subscription));
        let mut searches = 0;
        loop {
            tokio::select! {
                biased;
                Some(()) = asked_now.recv() => {
                    meanwhile().await;
                    searches += 1;
                    lets_go.send(()).expect("the answer waits");
                }
                () = &mut reading => return searches,
            }
        }
    }

    /// Who the Registry did not settle the number of two for, and why.
    async fn not_settled(&self) -> Vec<(String, String, i32)> {
        let listed = self.svc.pmir_refused().await.expect("the list");
        let of_two = listed.numbers_of_two.into_iter();
        let waits = of_two.flat_map(|number| number.not_settled);
        waits
            .map(
                |NotSettled {
                     patient,
                     reason,
                     asked,
                     ..
                 }| (patient, reason, asked),
            )
            .collect()
    }

    /// The one message that names who reading back found no answer for: its id and whom.
    async fn unanswered(&self) -> (String, Vec<String>) {
        let mut messages = list(&self.svc).await;
        messages.retain(|message| message.reason == "unanswered");
        assert_eq!(messages.len(), 1, "{messages:?}");
        let message = messages.remove(0);
        (message.message_id, message.identities)
    }

    /// The time each claim waits is over, and the applier looks: how many it asked about.
    async fn asked_again(&self) -> usize {
        sqlx::query("UPDATE party.pmir_number_claim SET ask_at = now()")
            .execute(&self.db.pool())
            .await
            .expect("the claims are due");
        let look = self.svc.pmir_ask_open_claims(&self.registry.subscription);
        let asked = Box::pin(look).await.expect("the look");
        while apply(&self.svc).await.is_some() {}
        asked
    }

    /// An operator settles the message `id` by `decision`.
    async fn settles(&self, id: &str, decision: Decision) -> Result<Settled, ServiceError> {
        let work = self
            .svc
            .pmir_settle(id, decision, "a steward looked them up");
        with_committer(Some(operator()), work).await
    }

    /// What an operator is shown before the claims of the message `id` end.
    async fn shows(&self, id: &str) -> Result<ToEnd, ServiceError> {
        let work = self.svc.pmir_to_end(id, &self.registry.subscription);
        with_committer(Some(operator()), work).await
    }

    /// An operator ends the claims of the message `id` as they were shown with `digest`.
    async fn ends_shown(&self, id: &str, digest: &str) -> Result<Ended, ServiceError> {
        let why = "a steward looked them up";
        let registry = &self.registry.subscription;
        let work = self.svc.pmir_end_claims(id, digest, why, registry);
        with_committer(Some(operator()), Box::pin(work)).await
    }

    /// An operator ends the claims of the message `id` as the Registry answers now.
    async fn ends(&self, id: &str) -> Result<Settled, ServiceError> {
        let shown = self.shows(id).await?;
        match self.ends_shown(id, &shown.digest).await? {
            Ended::Settled(settled) => Ok(settled),
            Ended::Changed(now) => panic!("nothing changed since {shown:?}: {now:?}"),
        }
    }

    /// Everybody is read back: the message that names the other patient, who waits for `reason`.
    async fn named_for(&self, reason: &str) -> String {
        self.reads_back().await;
        self.assert_claimed(reason).await;
        let why = [(self.other.clone(), reason.to_owned(), 1)];
        assert_eq!(self.not_settled().await, why, "the reason it keeps");
        let (message, named) = self.unanswered().await;
        assert_eq!(named, [self.other.as_str()], "they alone are named");
        message
    }

    async fn assert_ended(&self, case: &str) {
        assert_eq!(both(&self.svc).await, [], "{case}: nobody else has it");
        assert!(
            !told(&self.svc, self.two.first.2).await,
            "{case}: in no doubt"
        );
    }

    async fn assert_claimed(&self, case: &str) {
        let claim = (Some(self.two.first.0.clone()), vec![self.other.clone()]);
        assert_eq!(both(&self.svc).await, [claim], "{case}");
        assert!(told(&self.svc, self.two.first.2).await, "{case}");
    }
}

/// The message that takes the number off a patient without a `PERSON` is lost.
#[tokio::test]
async fn a_claim_without_a_person_ends_by_reading_back() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    claimed.reads_back().await;
    assert_eq!(both(&claimed.svc).await, [], "nobody else has it");
    assert!(
        !told(&claimed.svc, claimed.two.first.2).await,
        "the right patient's record is in no doubt"
    );
}

/// The message that takes the number off a patient with a `PERSON` is lost.
#[tokio::test]
async fn a_claim_of_a_patient_with_a_person_ends_by_reading_back() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    receive(
        &claimed.svc,
        "second",
        &claimed.two.second(&["NAT-B", "NAT-N"]),
    )
    .await;
    applied(&claimed.svc).await;
    decided(&claimed.two.second(&["NAT-B"]));
    claimed.reads_back().await;
    assert_eq!(both(&claimed.svc).await, [], "nobody else has it");
    for ehr in [claimed.two.first.2, claimed.two.second.2] {
        assert!(!told(&claimed.svc, ehr).await, "in no doubt");
    }
}

/// A patient the Registry still states the number for keeps their claim, and so does everybody
/// while it does not know the domain or does not answer whole.
#[tokio::test]
async fn a_claim_stays_while_the_registry_does_not_say_that_it_ended() {
    let claimed = Claimed::new().await;
    claimed.reads_back().await;
    claimed.assert_claimed("still stated").await;
    assert_eq!(claimed.not_settled().await, [], "that is an answer");

    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    searched(Some(domain_unknown()));
    claimed.reads_back().await;
    searched(None);
    claimed.assert_claimed("the domain is unknown").await;
    let why = |reason: &str| [(claimed.other.clone(), reason.to_owned(), 1)];
    assert_eq!(claimed.not_settled().await, why("domain-unknown"));
}

/// An answer that says there are more than it holds proves nothing.
#[tokio::test]
async fn a_claim_stays_while_a_search_is_not_whole() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    let part = ResponseTemplate::new(200)
        .insert_header("content-type", "application/fhir+json")
        .set_body_json(json!({ "resourceType": "Bundle", "type": "searchset", "total": 1 }));
    searched(Some(part));
    claimed.reads_back().await;
    searched(None);
    claimed.assert_claimed("not whole").await;
    let why = [(claimed.other.clone(), "registry-silent".to_owned(), 1)];
    assert_eq!(claimed.not_settled().await, why);
}

/// A survivor keeps the number of the patient merged into them, which their own state at the
/// Registry does not hold.
#[tokio::test]
async fn a_claim_stays_with_the_survivor_of_who_has_the_number() {
    let claimed = Claimed::new().await;
    let gone = unknown();
    let mut theirs = merged(&gone, &claimed.other);
    theirs.identifier = national(&gone, &["NAT-N"]).identifier;
    decided(&[
        unrecorded(&claimed.other, &["NAT-Z"]),
        Notice::Merged(Box::new(theirs)),
    ]);
    claimed.reads_back().await;
    claimed.assert_claimed("through the merged one").await;
    assert_eq!(claimed.not_settled().await, [], "that is an answer");
}

/// The message that merges a patient with a claim into another one is lost: reading back works
/// it in, and the claim is the survivor's when they have the number.
#[tokio::test]
async fn a_claim_of_a_merged_patient_goes_with_the_merge() {
    let claimed = Claimed::new().await;
    let survivor = unknown();
    decided(&[
        unrecorded(&survivor, &["NAT-N"]),
        merges(&claimed.other, &survivor),
    ]);
    claimed.reads_back().await;
    let theirs = (Some(claimed.two.first.0.clone()), vec![survivor]);
    assert_eq!(both(&claimed.svc).await, [theirs]);
    assert!(told(&claimed.svc, claimed.two.first.2).await);
}

/// A survivor the Registry does not state the number for has no claim on it.
#[tokio::test]
async fn a_claim_of_a_merged_patient_ends_when_the_survivor_has_no_such_number() {
    let claimed = Claimed::new().await;
    let survivor = unknown();
    decided(&[
        unrecorded(&survivor, &["NAT-Z"]),
        merges(&claimed.other, &survivor),
    ]);
    claimed.reads_back().await;
    claimed.assert_ended("merged").await;
}

/// The Registry fails for one number: its patient keeps the claim and is named, whoever is
/// behind them is read back and corrected, and the claim ends by itself once it answers.
#[tokio::test]
async fn a_number_the_registry_fails_for_holds_up_nobody() {
    let claimed = Claimed::new().await;
    let more = Shared::new(&claimed.svc).await;
    receive(&claimed.svc, "behind", &more.first(&["NAT-B"])).await;
    applied(&claimed.svc).await;
    assert!(claimed.other < more.first.0, "the other one is behind them");
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    for status in [403, 422, 500] {
        let number = format!("NAT-B{status}");
        decided(&more.first(&[&number]));
        claimed.begins().await;
        searched(Some(ResponseTemplate::new(status)));
        read_all(&claimed.svc, &claimed.registry.subscription).await;
        searched(None);
        while apply(&claimed.svc).await.is_some() {}
        claimed.assert_claimed("no answer").await;
        assert_eq!(
            opens(&claimed.svc, &number).await,
            [more.first.2],
            "{status}"
        );
    }
    assert_eq!(
        claimed.unanswered().await.1,
        [claimed.other.as_str()],
        "they alone are named"
    );
    let why = [(claimed.other.clone(), "registry-silent".to_owned(), 1)];
    assert_eq!(claimed.not_settled().await, why, "asked again after a wait");
    assert_eq!(claimed.asked_again().await, 1);
    claimed.assert_ended("it answers").await;
}

/// No message waits for the Registry while it is asked about a claim, whatever else differs.
#[tokio::test]
async fn no_receipt_waits_while_the_registry_is_asked_about_a_claim() {
    let claimed = Claimed::new().await;
    let second = claimed.two.second(&["NAT-B", "NAT-N"]);
    receive(&claimed.svc, "second", &second).await;
    applied(&claimed.svc).await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    decided(&claimed.two.second(&["NAT-C"]));
    let searches = claimed
        .reads_back_while(async || {
            // The lock of a receipt, which each one shares.
            let free: bool =
                sqlx::query_scalar("SELECT pg_try_advisory_xact_lock_shared(1919511920)")
                    .fetch_one(&claimed.db.pool())
                    .await
                    .expect("the lock is tried");
            assert!(free, "a message would wait for the answer");
        })
        .await;
    assert!(searches > 0, "the Registry is asked about the number");
    while apply(&claimed.svc).await.is_some() {}
    assert_eq!(opens(&claimed.svc, "NAT-C").await, [claimed.two.second.2]);
    claimed.assert_ended("both are corrected").await;
}

/// A message about the patient that comes in while the Registry is asked wins over its answer.
#[tokio::test]
async fn a_claim_stays_when_a_message_about_the_patient_comes_in_meanwhile() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    let searches = claimed
        .reads_back_while(async || {
            let again = [unrecorded(&claimed.other, &["NAT-N"])];
            receive(&claimed.svc, "again", &again).await;
        })
        .await;
    assert_eq!(searches, 1, "one claim");
    claimed
        .assert_claimed("the message is still to apply")
        .await;
    applied(&claimed.svc).await;
    claimed.assert_claimed("and says the same").await;
}

/// A patient the Registry has inactive or not at all keeps the claim, and the list says so. It
/// ends by itself once the Registry has them in use without the number.
#[tokio::test]
async fn a_claim_of_a_patient_not_in_use_ends_once_the_registry_has_them_again() {
    let claimed = Claimed::new().await;
    let mut inactive = national(&claimed.other, &["NAT-Z"]);
    inactive.active = Some(false.into());
    decided(&[Notice::Updated(Box::new(inactive))]);
    claimed.reads_back().await;
    claimed.assert_claimed("inactive").await;
    let why = |asked| [(claimed.other.clone(), "patient-unknown".to_owned(), asked)];
    assert_eq!(claimed.not_settled().await, why(1));

    left_out(&claimed.other);
    assert_eq!(claimed.asked_again().await, 1);
    claimed.assert_claimed("unknown").await;
    assert_eq!(claimed.not_settled().await, why(2));

    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    assert_eq!(claimed.asked_again().await, 1);
    claimed.assert_ended("in use again").await;
}

/// An operator ends the claim of a patient the Registry does not have, once a steward looked
/// them up. To close the message alone leaves it.
#[tokio::test]
async fn an_operator_ends_the_claim_of_a_patient_the_registry_does_not_have() {
    let claimed = Claimed::new().await;
    left_out(&claimed.other);
    claimed.reads_back().await;
    let (message, named) = claimed.unanswered().await;
    assert_eq!(named, [claimed.other.as_str()]);
    let closed = claimed.settles(&message, Decision::Discard).await;
    assert_eq!(closed.expect("closed").claims_ended, 0);
    claimed.assert_claimed("the message alone").await;

    claimed.reads_back().await;
    let (message, _) = claimed.unanswered().await;
    let closed = claimed.ends(&message).await;
    assert_eq!(closed.expect("closed").claims_ended, 1);
    claimed.assert_ended("the operator confirmed it").await;
}

/// What an operator confirms ends no claim of a patient the Registry did not answer about, and
/// none a message stated since.
#[tokio::test]
async fn an_operator_ends_no_claim_the_registry_can_still_state() {
    let claimed = Claimed::new().await;
    silent_about(&claimed.other);
    claimed.reads_back().await;
    let (message, _) = claimed.unanswered().await;
    let closed = claimed.ends(&message).await;
    assert_eq!(closed.expect("closed").claims_ended, 0);
    claimed.assert_claimed("it did not answer").await;

    crate::pmir_registry::answers_for(&claimed.other);
    left_out(&claimed.other);
    claimed.reads_back().await;
    let (message, _) = claimed.unanswered().await;
    receive(
        &claimed.svc,
        "again",
        &[unrecorded(&claimed.other, &["NAT-N"])],
    )
    .await;
    applied(&claimed.svc).await;
    assert_eq!(claimed.not_settled().await, [], "the message says it");
    let closed = claimed.ends(&message).await;
    assert_eq!(closed.expect("closed").claims_ended, 0);
    claimed.assert_claimed("stated since").await;
}

/// Only the message of the patients without an answer ends what they wait for.
#[tokio::test]
async fn another_refused_message_ends_no_claim() {
    let claimed = Claimed::new().await;
    let untyped =
        crate::pmir_refusals::fhir_patient(&claimed.two.first.0, &[("urn:example:untyped", "X-1")]);
    receive(
        &claimed.svc,
        "untyped",
        &[Notice::Updated(Box::new(untyped))],
    )
    .await;
    while apply(&claimed.svc).await.is_some() {}
    let refused = claimed.ends("untyped").await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
}

/// Why each claim ended or stayed.
fn because(settled: &Settled) -> Vec<Because> {
    settled.claims.iter().map(|claim| claim.because).collect()
}

/// The Registry has the patient in use with the number, and nothing of somebody they lead to:
/// that is its own reason, and no operator ends the claim.
#[tokio::test]
async fn a_claim_stays_when_somebody_the_patient_leads_to_is_not_answered() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    let second = claimed.two.second(&["NAT-B", "NAT-N"]);
    receive(&claimed.svc, "second", &second).await;
    applied(&claimed.svc).await;
    let more = Shared::new(&claimed.svc).await;
    receive(&claimed.svc, "more", &more.first(&["NAT-C"])).await;
    applied(&claimed.svc).await;
    decided(&claimed.two.second(&["NAT-B", "NAT-N", "NAT-C"]));
    left_out(&more.first.0);
    claimed.reads_back().await;

    let waits = claimed.two.second.0.clone();
    let claim = [(Some(claimed.two.first.0.clone()), vec![waits.clone()])];
    assert_eq!(both(&claimed.svc).await, claim, "read back");
    let why = [(waits, "related-unanswered".to_owned(), 1)];
    assert_eq!(claimed.not_settled().await, why);
    let (message, _) = claimed.unanswered().await;
    let closed = claimed.ends(&message).await.expect("closed");
    assert_eq!(closed.claims_ended, 0);
    assert_eq!(because(&closed), [Because::InUse]);
    assert_eq!(both(&claimed.svc).await, claim, "in use with the number");
}

/// An answer that does not read is its own reason, and no operator ends the claim.
#[tokio::test]
async fn a_claim_stays_when_the_answer_about_the_patient_does_not_read() {
    let claimed = Claimed::new().await;
    let mut unsaid = national(&claimed.other, &["NAT-N"]);
    unsaid.active = None;
    decided(&[Notice::Updated(Box::new(unsaid))]);
    let message = claimed.named_for("answer-unreadable").await;
    let closed = claimed.ends(&message).await.expect("closed");
    assert_eq!(closed.claims_ended, 0);
    assert_eq!(because(&closed), [Because::AnswerUnreadable]);
    claimed.assert_claimed("the answer does not read").await;
}

/// The Registry is asked at that moment: the patient is in use again since they were read back.
#[tokio::test]
async fn an_operator_ends_no_claim_of_a_patient_in_use_again() {
    let claimed = Claimed::new().await;
    left_out(&claimed.other);
    let message = claimed.named_for("patient-unknown").await;
    decided(&[unrecorded(&claimed.other, &["NAT-N"])]);
    let closed = claimed.ends(&message).await.expect("closed");
    assert_eq!(closed.claims_ended, 0);
    assert_eq!(because(&closed), [Because::InUse]);
    claimed.assert_claimed("in use again").await;
}

/// A Registry that does not answer at that moment ends nothing, whatever it said before.
#[tokio::test]
async fn an_operator_ends_no_claim_while_the_registry_does_not_answer() {
    let claimed = Claimed::new().await;
    left_out(&claimed.other);
    let message = claimed.named_for("patient-unknown").await;
    silent_about(&claimed.other);
    let closed = claimed.ends(&message).await.expect("closed");
    assert_eq!(closed.claims_ended, 0);
    assert_eq!(because(&closed), [Because::RegistrySilent]);
    claimed.assert_claimed("no answer").await;
}

/// The claims end only as they were shown: what the Registry answers otherwise by then is shown
/// again, and nothing is written.
#[tokio::test]
async fn claims_end_only_as_they_were_shown() {
    let claimed = Claimed::new().await;
    left_out(&claimed.other);
    let message = claimed.named_for("patient-unknown").await;
    let shown = claimed.shows(&message).await.expect("shown");
    let [claim] = shown.claims.as_slice() else {
        panic!("one claim: {shown:?}");
    };
    assert_eq!(
        (&claim.patient, claim.ends, claim.because),
        (&claimed.other, true, Because::NotInUse)
    );
    let written = serde_json::to_string(&shown).expect("it writes");
    assert!(!written.contains("NAT-"), "no number is shown");
    claimed.assert_claimed("shown alone").await;

    decided(&[unrecorded(&claimed.other, &["NAT-N"])]);
    let ended = claimed.ends_shown(&message, &shown.digest).await;
    let Ok(Ended::Changed(now)) = ended else {
        panic!("the Registry answers otherwise: {ended:?}");
    };
    assert_ne!(now.digest, shown.digest);
    assert_eq!(now.claims[0].because, Because::InUse);
    claimed.assert_claimed("not as shown").await;
    assert_eq!(claimed.unanswered().await.0, message, "it is still refused");

    left_out(&claimed.other);
    let ended = claimed.ends_shown(&message, &shown.digest).await;
    assert!(
        matches!(&ended, Ok(Ended::Settled(settled)) if settled.claims_ended == 1),
        "{ended:?}"
    );
    claimed.assert_ended("as it was shown").await;
}

/// Of two patients one message names, the one the Registry has not in use waits no longer, and
/// the other one waits on.
#[tokio::test]
async fn an_operator_ends_the_claim_of_one_and_keeps_the_other() {
    let claimed = Claimed::new().await;
    let third = unknown();
    receive(&claimed.svc, "third", &[unrecorded(&third, &["NAT-N"])]).await;
    applied(&claimed.svc).await;
    left_out(&claimed.other);
    let mut unsaid = national(&third, &["NAT-N"]);
    unsaid.active = None;
    decided(&[Notice::Updated(Box::new(unsaid))]);
    claimed.reads_back().await;
    let (message, _) = claimed.unanswered().await;
    let closed = claimed.ends(&message).await.expect("closed");
    assert_eq!(closed.claims_ended, 1);
    let claim = (Some(claimed.two.first.0.clone()), vec![third]);
    assert_eq!(both(&claimed.svc).await, [claim], "the third one waits on");
}
