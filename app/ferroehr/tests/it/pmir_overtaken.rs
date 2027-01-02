// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A refused message older than what else is known of its patients (#8865): neither the
//! upgrade nor a retry puts back what changed since, or closes what a later message
//! stated. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities:
//! the rules are our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::ehr_index::types::SubjectRef;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::unknown;
use crate::pmir_no_holder::applied;
use crate::pmir_operator::{retry, settle};
use crate::pmir_parts::{assert_refused, turns, upgraded, was_refused};
use crate::pmir_person::{consumer, declared, states};
use crate::pmir_refusals::{receive, trc};

/// A patient an older message, `old`, gives the pseudonym `before`, and what it was refused
/// for: another patient of it.
struct Moved {
    pix: String,
    before: String,
    since: String,
    other: String,
    /// The record under `since`; the one under `before` is somebody else's by now.
    record: EhrId,
}

impl Moved {
    /// The patient, and `old` refused whole for `reason`.
    async fn refused_for(svc: &FerroEhrService, db: &testkit::TestDb, reason: &str) -> Self {
        let [before, since] = [unknown(), unknown()];
        let mut records = Vec::new();
        for pseudonym in [&before, &since] {
            let subject = SubjectRef::person(pseudonym, CLINICAL);
            records.push(create_ehr_subject(svc, &subject).await);
        }
        let moved = Self {
            pix: unknown(),
            other: unknown(),
            record: records[1],
            before,
            since,
        };
        let old = [
            states(&moved.pix, &["NAT-OLD"], &[&moved.before]),
            states(&moved.other, &["NAT-OTHER"], &[&unknown()]),
        ];
        receive(svc, "old", &old).await;
        was_refused(db, "old", reason).await;
        moved
    }

    /// Receives the message `later`: a newer number, and `since` in place of `before`.
    async fn later(&self, svc: &FerroEhrService) {
        let later = [states(&self.pix, &["NAT-NEW"], &[&self.since])];
        receive(svc, "later", &later).await;
    }

    /// Asserts that the patient has what the later message states and nothing of the old one.
    async fn assert_stands(&self, svc: &FerroEhrService, db: &testkit::TestDb) {
        assert_eq!(
            trc(svc, NATIONAL, "NAT-NEW").await,
            [self.record],
            "the newer number opens the record"
        );
        assert_eq!(trc(svc, NATIONAL, "NAT-OLD").await, [], "the old one none");
        self.assert_not_back(db).await;
        let doubt = svc.pmir_refused().await.expect("the list").records_in_doubt;
        assert_eq!(doubt.len(), 0, "{doubt:?}");
    }

    /// Asserts that nobody declares the pseudonym of the old message.
    async fn assert_not_back(&self, db: &testkit::TestDb) {
        let now = declared(db).await;
        assert!(
            !now.iter().flatten().any(|one| *one == self.before),
            "{now:?}"
        );
    }
}

/// The later message was applied: the upgrade closes and puts back nothing.
#[tokio::test]
async fn the_upgrade_leaves_what_a_later_message_stated() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let moved = Moved::refused_for(&svc, &db, "pseudonym-held").await;
    moved.later(&svc).await;
    applied(&svc).await;
    moved.assert_stands(&svc, &db).await;

    upgraded(&db).await;
    turns(&svc).await;

    moved.assert_stands(&svc, &db).await;
    assert_refused(&svc, &[&[&moved.pix]]).await;
}

/// So does a retry, also of a message refused as `unanswered`.
#[tokio::test]
async fn a_retry_leaves_what_a_later_message_stated() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let moved = Moved::refused_for(&svc, &db, "unanswered").await;
    moved.later(&svc).await;
    applied(&svc).await;

    let answer = retry(&svc, "old").await;
    turns(&svc).await;

    moved.assert_stands(&svc, &db).await;
    let next = format!(
        "old names somebody else too, whose news is not applied: have the Registry announce {} \
         again",
        moved.other
    );
    assert_conflict(answer, "applied", &next);
}

/// Asserts that a retry was refused for the message `later`, which is `state`, and says
/// `next`.
pub(crate) fn assert_conflict(answer: Result<(), ServiceError>, state: &str, next: &str) {
    let refusal = answer.expect_err("an overtaken retry");
    assert!(matches!(refusal, ServiceError::Conflict(_)), "{refusal:?}");
    let told = refusal.to_string();
    for word in ["later", state, next] {
        assert!(told.contains(word), "{told}");
    }
}

/// The later message was settled, and nobody was tied yet: the old pseudonym would open
/// another patient's record. The upgrade puts a contested message back without its reason.
#[tokio::test]
async fn the_upgrade_puts_nothing_back_after_a_settled_message() {
    for reason in ["pseudonym-held", "contested"] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let moved = Moved::refused_for(&svc, &db, reason).await;
        moved.later(&svc).await;
        was_refused(&db, "later", "commit").await;
        settle(&svc, "later", Decision::Discard, "looked at")
            .await
            .expect("settled");

        if reason == "contested" {
            sqlx::query(
                "UPDATE party.pmir_message SET state = 'received', reason = NULL \
                 WHERE reason = 'contested'",
            )
            .execute(&db.pool())
            .await
            .expect("put back as by 0048");
        }
        upgraded(&db).await;
        turns(&svc).await;

        assert_eq!(trc(&svc, NATIONAL, "NAT-OLD").await, [], "{reason}");
        moved.assert_not_back(&db).await;
        assert_refused(&svc, &[&[&moved.pix]]).await;
    }
}

/// The upgrade leaves a message refused as `unanswered` where it is, and it counts.
#[tokio::test]
async fn the_upgrade_puts_nothing_back_after_an_unanswered_message() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let moved = Moved::refused_for(&svc, &db, "pseudonym-held").await;
    moved.later(&svc).await;
    was_refused(&db, "later", "unanswered").await;

    upgraded(&db).await;
    turns(&svc).await;

    assert_eq!(trc(&svc, NATIONAL, "NAT-OLD").await, [], "no record opens");
    moved.assert_not_back(&db).await;
    assert_refused(&svc, &[&[&moved.pix], &[&moved.pix]]).await;
}

/// A retry names the later message, whether that one is refused or settled.
#[tokio::test]
async fn a_retry_puts_nothing_back_after_a_refused_or_a_settled_message() {
    for state in ["refused", "settled"] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let moved = Moved::refused_for(&svc, &db, "pseudonym-held").await;
        moved.later(&svc).await;
        was_refused(&db, "later", "commit").await;
        if state == "settled" {
            settle(&svc, "later", Decision::Discard, "looked at")
                .await
                .expect("settled");
        }

        let answer = retry(&svc, "old").await;
        turns(&svc).await;

        assert_eq!(trc(&svc, NATIONAL, "NAT-OLD").await, [], "{state}");
        moved.assert_not_back(&db).await;
        let next = match state {
            "refused" => "retry later first".to_owned(),
            _ => format!("have the Registry announce {} again", moved.pix),
        };
        assert_conflict(answer, state, &next);
    }
}
