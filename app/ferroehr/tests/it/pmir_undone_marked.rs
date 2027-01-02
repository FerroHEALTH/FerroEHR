// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restriction or a hold on a document that goes to the other patient's record after an
//! undone merge (#8907): none is lost between the copy and the move, and the operator sees
//! what the copy does not have. No openEHR spec governs it: our own design.

use std::cell::Cell;
use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::not_on_copy::NotOnCopy;
use ferroehr::service::demographic::identity_feed::undone::{Review, State};
use ferroehr::versioning::committer::with_committer;
use sqlx::Connection as _;
use uuid::Uuid;

use crate::pmir_doubt_beside::{RESTRICTS, beside, waiting};
use crate::pmir_doubt_marked::{MARKS, UNTIL, delays, sets};
use crate::pmir_no_holder::{Known, announced};
use crate::pmir_operator::operator;
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{document, leave, merge, relocate, review, revise, undo, write};

/// The lock a move waits for before it keeps where the copy is.
const STOPS: i64 = 8907;

/// A document of the first patient in the record of the second, whose merge is undone.
async fn misplaced(svc: &FerroEhrService) -> ([Known; 2], Uuid, Review) {
    let both = announced(svc).await;
    merge(svc, &both).await;
    let written = write(svc, both[1].ehr, "of A").await;
    undo(svc, &both).await;
    let open = review(svc).await;
    (both, document(&written), open)
}

/// The object the copy of the one document moved for `done` is.
fn copied(done: &Review) -> Uuid {
    let decided = done.documents[0].decided.as_ref().expect("a decision");
    document(decided.moved_to.as_deref().expect("the copy"))
}

/// The one document of `review` with something somebody set after its move.
fn marked(review: &Review) -> &NotOnCopy {
    let [one] = review.not_on_copy.as_slice() else {
        panic!("one document: {review:?}")
    };
    one
}

/// Dismisses `marks` for the copy of `object`, as the operator.
async fn dismisses(
    svc: &FerroEhrService,
    merge: Uuid,
    (object, marks): (Uuid, &[&str]),
) -> Result<Review, ServiceError> {
    let marks: Vec<String> = marks.iter().map(|mark| (*mark).to_owned()).collect();
    let objects = [object];
    let work = svc.undone_merge_dismiss(merge, (&objects, &marks), "the copy needs none");
    Box::pin(with_committer(Some(operator()), work)).await
}

/// The move stops with its copy written and not yet known: whoever marks the document then
/// is told of the move once it goes on.
#[tokio::test]
async fn a_mark_set_between_the_copy_and_the_move_is_not_lost() {
    for mark in MARKS {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        delays(&svc).await;
        let pool = db.pool();
        let ([_, b], object, open) = misplaced(&svc).await;
        for statement in [
            "CREATE FUNCTION clinical.test_stops() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN PERFORM pg_advisory_xact_lock(8907); RETURN NEW; END $$",
            "CREATE TRIGGER test_stops BEFORE UPDATE OF moved_to ON clinical.undone_merge_decision \
             FOR EACH ROW EXECUTE FUNCTION clinical.test_stops()",
        ] {
            sqlx::query(statement)
                .execute(&pool)
                .await
                .expect("the move is made to stop");
        }
        let mut conn = acquire(&pool).await.expect("a connection");
        let mut before = conn.begin().await.expect("a transaction");
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(STOPS)
            .execute(&mut *before)
            .await
            .expect("the lock is taken");
        let (set, goes_on) = (Cell::new(false), Cell::new(false));
        let marking = async {
            while waiting(&pool).await < 1 {
                tokio::task::yield_now().await;
            }
            let told = sets(&svc, mark, (b.ehr, object)).await;
            set.set(true);
            told
        };
        let ending = async {
            while !set.get() && waiting(&pool).await < 2 {
                tokio::task::yield_now().await;
            }
            goes_on.set(true);
            before.rollback().await.expect("the move goes on");
        };
        let objects = [object];
        // The mark waits until the copy is committed. From then on the move stands still, one
        // exchange with the store further at most, until the mark is set: the deletion is later.
        let moving = async {
            let mut moving = pin!(relocate(&svc, &open, &objects, false));
            loop {
                if !goes_on.get() || set.get() || waiting(&pool).await > 0 {
                    let polled = poll_fn(|cx| Poll::Ready(moving.as_mut().poll(cx))).await;
                    if let Poll::Ready(done) = polled {
                        break done;
                    }
                }
                tokio::task::yield_now().await;
            }
        };

        let (done, told, ()) = tokio::join!(moving, marking, ending);

        let told = told.unwrap_or_else(|| panic!("{mark}: told of the move"));
        let listed = review(&svc).await;
        let copy = copied(&listed);
        assert_eq!(told.vo_id, VoId(copy), "{mark}");
        let one = marked(&listed);
        if mark == "access-delay" {
            assert!(one.copy_held_until.is_some(), "{mark}: {one:?}");
        } else {
            assert_eq!(one.marks, [mark]);
        }
        // A restriction keeps the deletion out, so that move waits for it.
        assert_eq!(done.is_err(), mark == "restriction", "{mark}: {done:?}");
    }
}

#[tokio::test]
async fn a_retention_hold_of_before_goes_along() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ([_, b], object, open) = misplaced(&svc).await;
    sets(&svc, "retention-hold", (b.ehr, object)).await;

    let done = relocate(&svc, &open, &[object], false)
        .await
        .expect("it is moved");

    let held: bool = sqlx::query_scalar(
        "SELECT retention_hold_at IS NOT NULL FROM clinical.vo_head WHERE vo_id = $1",
    )
    .bind(copied(&done))
    .fetch_one(&db.pool())
    .await
    .expect("the copy");
    assert!(held, "the copy is held as well");
    assert_eq!(done.not_on_copy, []);
}

#[tokio::test]
async fn a_document_a_professional_holds_back_goes_along_with_the_hold() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    delays(&svc).await;
    let ([a, b], object, open) = misplaced(&svc).await;
    sets(&svc, "access-delay", (b.ehr, object)).await;

    let until: jiff::Timestamp = UNTIL.parse().expect("an instant");
    let listed = serde_json::to_value(review(&svc).await).expect("the review as JSON");
    let end = listed["documents"][0]["held_from_patient_until"].as_str();
    assert_eq!(end.and_then(|end| end.parse().ok()), Some(until));

    let done = relocate(&svc, &open, &[object], false)
        .await
        .expect("it goes with its hold");

    assert_eq!(documents_in(&db, a.ehr).await, 1, "one copy");
    let copy = VoId(copied(&done));
    let withheld = svc.is_object_withheld(copy).await;
    assert!(withheld.expect("the mark reads"), "held from its patient");
    let held = svc
        .access_delay_register(a.ehr)
        .await
        .expect("the register");
    let ends: Vec<_> = held
        .iter()
        .map(|one| (one.vo_id, one.withheld_until))
        .collect();
    assert_eq!(ends, [(copy, until)]);
    assert_eq!(marked(&done).copy_held_until, Some(until));
}

#[tokio::test]
async fn a_document_corrected_since_its_move_was_refused_can_be_left() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    delays(&svc).await;
    let ([a, b], object, open) = misplaced(&svc).await;
    let objects = [object];
    let moving = relocate(&svc, &open, &objects, false);
    let refused = beside(&db.pool(), (&RESTRICTS, object), 1, moving).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "restricted once its move had begun: {refused:?}"
    );
    svc.lift_restriction(b.ehr, Some(VoId(object)))
        .await
        .expect("lifted");
    let listed = review(&svc).await;
    let undecided = listed.documents[0].decided.as_ref();
    assert!(undecided.is_none(), "nothing was moved: {undecided:?}");

    let read = listed.documents[0].versions[0].version_uid.clone();
    revise(&svc, b.ehr, &read).await;

    let left = leave(
        &svc,
        &review(&svc).await,
        &[object],
        "corrected where it stands",
    )
    .await
    .expect("it is undecided");
    assert_eq!(left.state, State::Decided);
    assert_eq!(documents_in(&db, a.ehr).await, 0, "no copy is made");
}

/// How many documents `ehr` has.
async fn documents_in(db: &testkit::TestDb, ehr: EhrId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.vo_head WHERE ehr_id = $1 AND kind = 'COMPOSITION'",
    )
    .bind(ehr)
    .fetch_one(&db.pool())
    .await
    .expect("they are counted")
}

#[tokio::test]
async fn the_list_names_a_closed_merge_until_its_marks_are_dismissed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ([_, b], object, open) = misplaced(&svc).await;
    relocate(&svc, &open, &[object], false)
        .await
        .expect("it is moved");
    let counted = async || {
        let listed = svc.undone_merges().await.expect("the list reads");
        listed.undone_merges[0].not_on_copies
    };
    assert_eq!(counted().await, 0);

    for mark in ["restriction", "retention-hold"] {
        let told = sets(&svc, mark, (b.ehr, object)).await;
        assert!(told.is_some(), "{mark}: told of the move");
    }
    assert_eq!(counted().await, 1, "one document");
    let id = open.merge.id;
    let one = dismisses(&svc, id, (object, &["restriction"])).await;
    assert!(
        matches!(one, Err(ServiceError::Conflict(_))),
        "the other one is not named: {one:?}"
    );

    let done = dismisses(&svc, id, (object, &["restriction", "retention-hold"]))
        .await
        .expect("both are dismissed");

    let listed = marked(&done);
    assert!(listed.marks.is_empty(), "{listed:?}");
    assert_eq!(listed.dismissed[0].marks, ["restriction", "retention-hold"]);
    assert_eq!(listed.dismissed[0].by, operator().subject);
    assert_eq!(counted().await, 0);
}
