// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restriction or a hold that somebody sets on a document after it was moved (#8907): they
//! are told of the move, and the operator sees what the copy does not have until it is set
//! there or dismissed. No openEHR spec governs it: our own design.

use std::sync::LazyLock;

use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::ToDo;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::service::demographic::identity_feed::not_on_copy::NotOnCopy;
use ferroehr::storage::marked_after_move::Copied;
use ferroehr::versioning::committer::with_committer;
use sqlx::Connection as _;
use uuid::Uuid;

use crate::pmir_doubt_back::{copy_in, takes_back};
use crate::pmir_doubt_beside::waiting;
use crate::pmir_doubt_sorted::{DECIDER, moves, nobodys};
use crate::pmir_operator::operator;
use crate::pmir_person::consumer;

/// The three marks, by the words of the list.
pub(crate) const MARKS: [&str; 3] = ["access-delay", "restriction", "retention-hold"];

/// Those an operator sets on the copy.
const BY_HAND: [&str; 2] = ["restriction", "retention-hold"];

/// Until when a professional holds a document back in these cases.
pub(crate) static UNTIL: LazyLock<String> = LazyLock::new(|| {
    let day = jiff::SignedDuration::from_hours(24);
    let until = (jiff::Timestamp::now() + day).round(jiff::Unit::Microsecond);
    until.expect("the precision of the store").to_string()
});

/// Lets a professional hold a document back from the patient.
pub(crate) async fn delays(svc: &FerroEhrService) {
    svc.put_policy_register(
        Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": [], "max_delay": "72h"}"#,
    )
    .await
    .expect("the delay is on");
}

/// Sets `mark` on the document `object` of `ehr`; what whoever sets it is told.
pub(crate) async fn sets(
    svc: &FerroEhrService,
    mark: &str,
    (ehr, object): (EhrId, Uuid),
) -> Option<Copied> {
    let object = VoId(object);
    let set = match mark {
        "restriction" => {
            svc.restrict_processing(ehr, Some(object), "gdpr-18-1-a", None)
                .await
        }
        "retention-hold" => svc.set_retention_hold(object, true).await,
        _ => {
            svc.delay_person_access(ehr, object, Some(&UNTIL), Some("to explain first"))
                .await
        }
    };
    set.expect("the mark is set")
}

/// The record `ehr` as the operator reads it.
async fn reads(svc: &FerroEhrService, ehr: EhrId) -> SortedRecord {
    Box::pin(with_committer(Some(operator()), svc.record_in_doubt(ehr)))
        .await
        .expect("the record reads")
}

/// Dismisses `marks` for the copy of `object` of `ehr`.
async fn dismisses(
    svc: &FerroEhrService,
    ehr: EhrId,
    (object, marks): (Uuid, &[&str]),
) -> Result<SortedRecord, ServiceError> {
    let marks: Vec<String> = marks.iter().map(|mark| (*mark).to_owned()).collect();
    let objects = [object];
    let work = svc.dismiss_in_doubt(ehr, (&objects, &marks), (DECIDER, "the copy needs none"));
    Box::pin(with_committer(Some(operator()), work)).await
}

/// The version the one document of `record` became.
fn became(record: &SortedRecord) -> String {
    let [listed] = record.documents.as_slice() else {
        panic!("one document: {record:?}")
    };
    let decided = listed.decided.as_ref().expect("a move");
    decided.moved_to.clone().expect("the copy")
}

/// The one document of `record` with something to do on its copy.
fn open(record: &SortedRecord) -> &NotOnCopy {
    let [one] = record.not_on_copy.as_slice() else {
        panic!("one document: {record:?}")
    };
    one
}

#[tokio::test]
async fn whoever_marks_a_moved_document_is_told_and_the_operator_sees_it_until_the_copy_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let (copy, version) = (copy_in(&record), became(&record));
    assert!(record.not_on_copy.is_empty(), "nothing is to do yet");

    for mark in MARKS {
        let told = sets(&svc, mark, (two.ehr, document)).await;
        let told = told.unwrap_or_else(|| panic!("{mark}: told of the move"));
        assert_eq!(
            (told.ehr_id, told.version_uid.as_str()),
            (own, version.as_str()),
            "{mark}"
        );
    }
    let record = reads(&svc, two.ehr).await;
    let listed = open(&record);
    assert_eq!(listed.marks, BY_HAND);
    let until: jiff::Timestamp = UNTIL.parse().expect("an instant");
    assert_eq!(listed.copy_held_until, Some(until), "held by itself");
    assert_eq!((listed.object_id, listed.ehr_id), (document, two.ehr));
    assert_eq!(
        (listed.copy_ehr_id, listed.copy_version_uid.as_str()),
        (own, version.as_str())
    );

    for (at, mark) in BY_HAND.iter().enumerate() {
        assert_eq!(sets(&svc, mark, (own, copy)).await, None, "{mark}: no move");
        let left = reads(&svc, two.ehr).await.not_on_copy;
        let left: Vec<String> = left.into_iter().flat_map(|one| one.marks).collect();
        assert_eq!(left, BY_HAND[at + 1..], "{mark} is on the copy");
    }
}

#[tokio::test]
async fn a_mark_the_copy_has_already_leaves_the_operator_nothing_to_do() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = copy_in(&record);

    for mark in MARKS {
        sets(&svc, mark, (own, copy)).await;
        let told = sets(&svc, mark, (two.ehr, document)).await;
        assert!(told.is_some(), "{mark}: told of the move all the same");
    }

    assert_eq!(reads(&svc, two.ehr).await.not_on_copy, []);
}

#[tokio::test]
async fn an_operator_dismisses_it_with_a_reason_and_a_new_one_is_listed_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let nothing = dismisses(&svc, two.ehr, (document, &["restriction"])).await;
    assert!(
        matches!(nothing, Err(ServiceError::Conflict(_))),
        "{nothing:?}"
    );
    sets(&svc, "restriction", (two.ehr, document)).await;

    let record = dismisses(&svc, two.ehr, (document, &["restriction"]))
        .await
        .expect("dismissed");

    let listed = open(&record);
    assert!(listed.marks.is_empty(), "{listed:?}");
    let [dismissed] = listed.dismissed.as_slice() else {
        panic!("who and why: {listed:?}")
    };
    assert_eq!(dismissed.marks, ["restriction"]);
    assert_eq!(dismissed.decided_by.as_deref(), Some(DECIDER));
    assert_eq!(dismissed.reason.as_deref(), Some("the copy needs none"));

    sets(&svc, "restriction", (two.ehr, document)).await;
    assert_eq!(open(&reads(&svc, two.ehr).await).marks, ["restriction"]);
}

#[tokio::test]
async fn a_restriction_that_is_lifted_leaves_nothing_to_do() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    sets(&svc, "restriction", (two.ehr, document)).await;
    assert_eq!(open(&reads(&svc, two.ehr).await).marks, ["restriction"]);

    svc.lift_restriction(two.ehr, Some(VoId(document)))
        .await
        .expect("lifted");

    assert_eq!(reads(&svc, two.ehr).await.not_on_copy, []);
}

/// The document is at its third place then: what is set on the first concerns the third.
#[tokio::test]
async fn the_copy_of_a_document_that_came_back_is_the_one_that_stands() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let passed = copy_in(&record);
    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let stands: String = sqlx::query_scalar(
        "SELECT vo_id::text FROM clinical.vo_head \
          WHERE ehr_id = $1 AND kind = 'COMPOSITION' AND lifecycle_state <> '523'",
    )
    .bind(two.ehr)
    .fetch_one(&db.pool())
    .await
    .expect("one stands");

    for (ehr, object) in [(two.ehr, document), (own, passed)] {
        let told = sets(&svc, "retention-hold", (ehr, object)).await;
        let version = told.expect("the copy").version_uid;
        assert!(version.starts_with(&stands), "{version} is not {stands}");
    }
    let listed = reads(&svc, two.ehr).await.not_on_copy;
    assert_eq!(listed.len(), 2, "{listed:?}");

    let stands = Uuid::parse_str(&stands).expect("an id");
    assert_eq!(
        sets(&svc, "retention-hold", (two.ehr, stands)).await,
        None,
        "it stands"
    );
    assert_eq!(reads(&svc, two.ehr).await.not_on_copy, []);
}

/// Each act waits for a move that holds its locks, and is told of it once the move ends.
#[tokio::test]
async fn a_mark_that_waits_for_a_move_is_told_of_it() {
    for mark in MARKS {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        delays(&svc).await;
        let pool = db.pool();
        let (two, document, own) = nobodys(&svc).await;
        // The move stops here, behind its own locks, until this transaction ends.
        let mut conn = acquire(&pool).await.expect("a connection");
        let mut before = conn.begin().await.expect("a transaction");
        sqlx::query(
            "INSERT INTO clinical.undone_merge_decision \
                    (merge_id, ehr_id, vo_id, decision, reason, decided_by, done_at) \
             SELECT q.id, $1, $2, 'leave', '', 'a case', now() FROM party.pmir_question q",
        )
        .bind(two.ehr)
        .bind(document)
        .execute(&mut *before)
        .await
        .expect("the row of the move is taken");
        let until = async |sessions: i64| {
            while waiting(&pool).await < sessions {
                tokio::task::yield_now().await;
            }
        };
        let objects = [document];
        let marking = async {
            until(1).await;
            sets(&svc, mark, (two.ehr, document)).await
        };
        let ending = async {
            until(2).await;
            before.rollback().await.expect("the move goes on");
        };

        let (record, told, ()) =
            tokio::join!(moves(&svc, two.ehr, &objects, Some(own)), marking, ending);

        let record = record.expect("it goes");
        let told = told.unwrap_or_else(|| panic!("{mark}: told of the move"));
        assert_eq!(told.version_uid, became(&record), "{mark}");
        let record = reads(&svc, two.ehr).await;
        let listed = open(&record);
        if mark == "access-delay" {
            assert!(listed.copy_held_until.is_some(), "{mark}: {listed:?}");
        } else {
            assert_eq!(listed.marks, [mark]);
        }
    }
}

/// The patient reads a result nobody explained only once, so their copy is held with it.
#[tokio::test]
async fn a_hold_of_a_professional_is_on_the_copy_at_once_and_ends_with_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = copy_in(&record);

    sets(&svc, "access-delay", (two.ehr, document)).await;

    let withheld = svc.is_object_withheld(VoId(copy)).await;
    assert!(withheld.expect("the mark reads"), "held from its patient");
    let held = svc.access_delay_register(own).await.expect("the register");
    let [placed] = held.as_slice() else {
        panic!("one hold: {}", held.len())
    };
    let until: jiff::Timestamp = UNTIL.parse().expect("an instant");
    assert_eq!(
        (placed.vo_id, placed.basis.as_str(), placed.withheld_until),
        (VoId(copy), "professional", until)
    );
    assert_eq!(
        placed.note.as_deref(),
        Some("placed with the hold on the document this one was moved from"),
        "and nothing of what was said about the other patient"
    );
    svc.release_person_access(own, VoId(copy))
        .await
        .expect("it is explained");
    assert_eq!(reads(&svc, two.ehr).await.not_on_copy, []);
}

/// Somebody sets a mark between the reading of the list and the dismissal.
#[tokio::test]
async fn a_hold_that_is_repeated_does_not_close_a_copy_that_was_explained() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = VoId(copy_in(&record));
    sets(&svc, "access-delay", (two.ehr, document)).await;
    svc.release_person_access(own, copy)
        .await
        .expect("it is explained there");

    let told = sets(&svc, "access-delay", (two.ehr, document)).await;

    assert!(told.is_some(), "told of the move as before");
    let withheld = svc.is_object_withheld(copy).await;
    assert!(!withheld.expect("the mark reads"), "its patient reads it");
    let held = svc.access_delay_register(own).await.expect("the register");
    assert_eq!(held.len(), 1, "the one that was released");
}

#[tokio::test]
async fn a_hold_on_the_copy_ends_at_the_limit_of_the_copy() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = copy_in(&record);
    sets(&svc, "access-delay", (own, copy)).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;

    svc.delay_person_access(two.ehr, VoId(document), None, Some("to explain first"))
        .await
        .expect("held for as long as the register lets it");

    let held = svc.access_delay_register(own).await.expect("the register");
    let [placed, first] = held.as_slice() else {
        panic!("two holds: {}", held.len())
    };
    let longest = jiff::SignedDuration::from_hours(72);
    assert_eq!(placed.withheld_until, first.withheld_at + longest);
}

#[tokio::test]
async fn a_mark_nobody_read_is_not_dismissed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    sets(&svc, "retention-hold", (two.ehr, document)).await;
    let read = open(&reads(&svc, two.ehr).await).marks.clone();
    sets(&svc, "restriction", (two.ehr, document)).await;
    let read: Vec<&str> = read.iter().map(String::as_str).collect();

    let refused = dismisses(&svc, two.ehr, (document, &read)).await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    let record = reads(&svc, two.ehr).await;
    assert_eq!(open(&record).marks, BY_HAND, "both are still to set");
}

/// Nothing is in doubt about the record any more, and the list still leads to the mark.
#[tokio::test]
async fn the_list_names_a_record_somebody_emptied_while_a_mark_is_to_set() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let work = svc.record_in_doubt_is_empty(two.ehr, (DECIDER, "all are moved"));
    Box::pin(with_committer(Some(operator()), work))
        .await
        .expect("it is empty");
    let listed = async || {
        let feed = svc.pmir_refused().await.expect("the list reads");
        let of = feed.records_in_doubt.into_iter();
        of.filter(|one| one.ehr_id == two.ehr)
            .map(|one| (one.to_do, one.not_on_copies))
            .collect::<Vec<_>>()
    };
    assert_eq!(listed().await, []);

    sets(&svc, "restriction", (two.ehr, document)).await;

    assert_eq!(listed().await, [(ToDo::MarksNotOnCopies, 1)]);
    dismisses(&svc, two.ehr, (document, &["restriction"]))
        .await
        .expect("dismissed");
    assert_eq!(listed().await, []);
}
