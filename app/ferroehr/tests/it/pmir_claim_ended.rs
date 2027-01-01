// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A claim on a number ends by reading its patient back when the message that says so was
//! lost (#8879): only when the Registry answers, has the patient in use and knows the domain,
//! and states the number for them no more. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's
//! handling to its capabilities: our own design.

use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::ask::{Asked, Round};
use ferroehr::service::demographic::identity_feed::read_back::ReadBack;
use wiremock::ResponseTemplate;

use crate::pmir_apart::{merges, unknown};
use crate::pmir_ask::asked;
use crate::pmir_no_holder::applied;
use crate::pmir_one_number::{Shared, both, told, unrecorded};
use crate::pmir_operator::read_back;
use crate::pmir_person::consumer;
use crate::pmir_read_back::read_all;
use crate::pmir_refusals::{apply, receive};
use crate::pmir_registry::{Registry, decided, domain_unknown, left_out, registry, searched};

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

/// A patient the Registry still states the number for, one it does not know and one it
/// merged into another keep their claim, and so does everybody while it does not know the
/// domain.
#[tokio::test]
async fn a_claim_stays_while_the_registry_does_not_say_that_it_ended() {
    let claimed = Claimed::new().await;
    claimed.reads_back().await;
    claimed.assert_claimed("still stated").await;

    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    searched(Some(domain_unknown()));
    claimed.reads_back().await;
    searched(None);
    claimed.assert_claimed("the domain is unknown").await;

    let survivor = unknown();
    decided(&[
        unrecorded(&survivor, &["NAT-Z"]),
        merges(&claimed.other, &survivor),
    ]);
    claimed.reads_back().await;
    claimed.assert_claimed("merged").await;

    left_out(&claimed.other);
    claimed.reads_back().await;
    claimed.assert_claimed("the patient is unknown").await;
}

/// A Registry that does not answer ends nothing, and the step is done again.
#[tokio::test]
async fn a_claim_stays_while_the_registry_does_not_answer() {
    let claimed = Claimed::new().await;
    decided(&[unrecorded(&claimed.other, &["NAT-Z"])]);
    claimed.begins().await;
    searched(Some(ResponseTemplate::new(403)));
    let failed = loop {
        let step = claimed
            .svc
            .pmir_read_back_next(&claimed.registry.subscription);
        match Box::pin(step).await {
            Ok(ReadBack::Read | ReadBack::Busy) => {}
            Ok(ReadBack::Idle) => break false,
            Err(_) => break true,
        }
    };
    searched(None);
    assert!(failed, "the step that asks about the number fails");
    claimed.assert_claimed("no answer").await;

    read_all(&claimed.svc, &claimed.registry.subscription).await;
    assert_eq!(both(&claimed.svc).await, [], "and ends once it answers");
}
