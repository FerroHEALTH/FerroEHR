// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document that a professional holds back from the patient (EHDS Art. 3(3)) goes to the
//! record it belongs in, and its copy is held from the patient there from its first moment
//! (#8922). No openEHR spec governs it: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::storage::access_delay::AccessDelayRow;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::operator_acts::{drained, recording};
use crate::pmir_doubt_back::{copy_in, takes_back};
use crate::pmir_doubt_marked::{UNTIL, delays, sets};
use crate::pmir_doubt_sorted::{moves, nobodys};
use crate::pmir_person::{consumer, reopened};

/// The time a professional holds a document back until in these cases.
fn until() -> jiff::Timestamp {
    UNTIL.parse().expect("an instant")
}

/// The holds in the register of `ehr`, the newest first.
async fn holds(svc: &FerroEhrService, ehr: EhrId) -> Vec<AccessDelayRow> {
    svc.access_delay_register(ehr).await.expect("the register")
}

/// Whether the patient does not read `object` themself.
async fn withheld(svc: &FerroEhrService, object: Uuid) -> bool {
    svc.is_object_withheld(VoId(object))
        .await
        .expect("the mark reads")
}

/// What the operator reads of the one document of `record` that stands.
fn standing(record: &SortedRecord) -> Value {
    let listed = serde_json::to_value(record).expect("the record as JSON");
    let documents = listed["documents"].as_array().expect("documents");
    let standing = documents.iter().find(|one| one["deleted"] == json!(false));
    standing.expect("one stands").clone()
}

/// The object of the one document that stands in `ehr`.
async fn stands_in(svc: &FerroEhrService, ehr: EhrId) -> Uuid {
    let record = svc.record_in_doubt(ehr).await.expect("the record reads");
    let object = standing(&record)["object_id"].clone();
    serde_json::from_value(object).expect("an id")
}

#[tokio::test]
async fn the_copy_of_a_held_document_is_held_until_the_same_time() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;

    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes with its hold");

    let copy = copy_in(&record);
    assert!(withheld(&svc, copy).await, "held from its patient");
    let held = holds(&svc, own).await;
    let [placed] = held.as_slice() else {
        panic!("one hold: {}", held.len())
    };
    assert_eq!(
        (placed.vo_id, placed.basis.as_str(), placed.withheld_until),
        (VoId(copy), "professional", until())
    );
    assert_eq!(
        placed.note.as_deref(),
        Some("placed with the hold on the document this one was moved from"),
        "and nothing of what was said about the other patient"
    );
    let listed: Vec<_> = record
        .not_on_copy
        .iter()
        .map(|one| (one.object_id, one.marks.len(), one.copy_held_until))
        .collect();
    assert_eq!(listed, [(document, 0, Some(until()))]);
}

#[tokio::test]
async fn the_operator_reads_when_the_hold_ends_and_not_why_it_is_there() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, _) = nobodys(&svc).await;
    let read = svc.record_in_doubt(two.ehr).await.expect("the record");
    assert_eq!(standing(&read)["held_from_patient_until"], Value::Null);
    sets(&svc, "access-delay", (two.ehr, document)).await;

    let read = svc.record_in_doubt(two.ehr).await.expect("the record");

    let listed = standing(&read);
    let end: jiff::Timestamp = listed["held_from_patient_until"]
        .as_str()
        .expect("the end of the hold")
        .parse()
        .expect("an instant");
    assert_eq!(end, until());
    assert!(!listed.to_string().contains("to explain first"), "{listed}");
}

#[tokio::test]
async fn a_hold_that_ends_before_the_move_goes_along_as_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    for statement in [
        "UPDATE clinical.access_delay SET withheld_at = withheld_at - interval '2 days', \
                withheld_until = withheld_until - interval '2 days'",
        "UPDATE clinical.vo_head \
            SET person_withheld_until = person_withheld_until - interval '2 days'",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("its end passes");
    }

    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");

    assert!(!withheld(&svc, copy_in(&record)).await, "the patient reads");
    assert!(holds(&svc, own).await.is_empty(), "no hold");
}

#[tokio::test]
async fn a_document_moved_more_than_once_keeps_the_end_of_its_first_hold() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let back = stands_in(&svc, two.ehr).await;
    assert!(withheld(&svc, back).await, "held where it came back");

    moves(&svc, two.ehr, &[back], Some(own))
        .await
        .expect("it goes again");

    for (ehr, count) in [(two.ehr, 2), (own, 2)] {
        let held = holds(&svc, ehr).await;
        assert_eq!(held.len(), count, "a hold for each place it was at");
        assert!(held.iter().all(|one| one.withheld_until == until()));
    }
}

/// What was explained to the patient it did not belong to was not explained to this one.
#[tokio::test]
async fn a_release_at_the_wrong_patient_does_not_open_what_comes_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    svc.release_person_access(own, VoId(copy_in(&record)))
        .await
        .expect("it is explained there");

    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");

    let back = stands_in(&svc, two.ehr).await;
    assert!(withheld(&svc, back).await, "held from its own patient");
    let held = holds(&svc, two.ehr).await;
    let placed = held.iter().find(|one| one.vo_id == VoId(back));
    assert_eq!(placed.expect("its hold").withheld_until, until());
}

#[tokio::test]
async fn the_later_end_counts_for_a_document_that_comes_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let later = until() + jiff::SignedDuration::from_hours(24);
    svc.delay_person_access(
        own,
        VoId(copy_in(&record)),
        Some(&later.to_string()),
        Some("the specialist is away"),
    )
    .await
    .expect("held for longer there");

    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");

    let back = stands_in(&svc, two.ehr).await;
    let held = holds(&svc, two.ehr).await;
    let ends: Vec<_> = held
        .iter()
        .filter(|one| one.vo_id == VoId(back))
        .map(|one| one.withheld_until)
        .collect();
    assert_eq!(ends, [later]);
}

/// The command of an operator is a process of its own that has read no register yet.
#[tokio::test]
async fn the_hold_on_the_copy_ends_at_the_limit_of_the_register() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    svc.put_policy_register(
        Register::AccessDelay,
        1,
        r#"{"enabled": true, "categories": [], "max_delay": "2h"}"#,
    )
    .await
    .expect("the limit is shorter now");
    let command = reopened(&db).await;

    moves(&command, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");

    let held = holds(&svc, own).await;
    let [placed] = held.as_slice() else {
        panic!("one hold: {}", held.len())
    };
    let longest = jiff::SignedDuration::from_hours(2);
    assert_eq!(placed.withheld_until, placed.withheld_at + longest);
}

/// A hold of a category is placed on a copy as on any new document.
#[tokio::test]
async fn the_command_of_an_operator_holds_the_copy_of_a_category() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    svc.put_policy_register(
        Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
    )
    .await
    .expect("the delay is on");
    let policy = svc.policy_registers().access_delay().policy.clone();
    let category = policy.expect("the policy").categories()[0].clone();
    let (two, document, own) = nobodys(&svc).await;
    sqlx::query(
        "INSERT INTO clinical.category_map (key_kind, key, category) \
         VALUES ('archetype', lower('openEHR-EHR-COMPOSITION.encounter.v1'), $1)",
    )
    .bind(category)
    .execute(&db.pool())
    .await
    .expect("the category is mapped");
    let command = reopened(&db).await;

    let record = moves(&command, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");

    assert!(withheld(&svc, copy_in(&record)).await, "held as a new one");
}

#[tokio::test]
async fn the_hold_on_the_copy_is_in_the_access_log_of_its_record() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, handle) = recording(consumer(&db).await, &pool).await;
    delays(&svc).await;
    let (two, document, own) = nobodys(&svc).await;
    sets(&svc, "access-delay", (two.ehr, document)).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = copy_in(&record);
    drained(svc, handle).await;

    for (ehr, object) in [(two.ehr, document), (own, copy)] {
        let named: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.access_trail \
              WHERE ehr_id = $1 AND action = 'C' AND resource_id LIKE 'access-delay:%'",
        )
        .bind(ehr.0.to_string())
        .fetch_all(&pool)
        .await
        .expect("the access trail reads");
        assert_eq!(named, [format!("access-delay:{object}")]);
    }
}
