// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A replay after a restore takes no other person's document with an erased record (#8711):
//! a document that moved on from it after the backup goes to the record it was in, and where
//! that cannot be, or no line says it, the erased record is held under a restriction and a
//! person is told. No openEHR spec governs a restore or a move: our own design.

use std::collections::BTreeMap;

use ferroehr::error::ServiceError;
use ferroehr::extensions::outbox::{After, OutboxDomain};
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::journal::JournalPlan;
use ferroehr::service::admin::recovery::{Reason, Standing};
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::withdrawals::store;
use uuid::Uuid;

use crate::journal_replay::{begun, gone, journal, lost};
use crate::pmir_no_holder::known;
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{document, merge, undo, write};
use crate::policy_fixtures::{grant_reader, granting};
use crate::restored_erasures::{
    Moving, journalled, left, moved_on, plain, pool_of, replayed_on, restored, restrict,
    restrictions,
};
use crate::withdrawals::Place;

/// The restrictions in force on `ehr` as a whole.
pub(crate) async fn whole(db: &testkit::TestDb, ehr: EhrId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.restriction \
          WHERE ehr_id = $1 AND vo_id IS NULL AND lifted_at IS NULL",
    )
    .bind(ehr.0)
    .fetch_one(&db.pool())
    .await
    .expect("the register reads")
}

/// The EHR that holds `document`, and whether it stands with content there.
async fn stands_in(db: &testkit::TestDb, document: Uuid) -> Option<(Uuid, bool)> {
    sqlx::query_as(
        "SELECT h.ehr_id, h.lifecycle_state <> '523' AND v.body IS NOT NULL \
           FROM clinical.vo_head h JOIN clinical.version v \
             ON v.vo_id = h.vo_id AND v.sys_version = h.head_sys_version WHERE h.vo_id = $1",
    )
    .bind(document)
    .fetch_optional(&db.pool())
    .await
    .expect("the document reads")
}

/// `ehr` is there, under a restriction as a whole, and shows `document` to nobody: each way
/// in is refused or leaves it out. A patient registered beside it is served as usual.
async fn held(db: &testkit::TestDb, ehr: EhrId, document: Uuid) {
    assert_eq!(whole(db, ehr).await, 1, "it is held");
    let stands = stands_in(db, document).await;
    assert_eq!(stands, Some((ehr.0, true)), "the document is kept");
    let svc = granting(plain(db)).await;
    let other = crate::fixtures::create_ehr(&svc).await;
    let theirs = crate::pmir_undone::document(&write(&svc, other, "Another Patient").await);
    for (ehr, document, closed) in [(ehr, document, true), (other, theirs, false)] {
        let ways = [
            ("EHR", svc.ehr_read(ehr).await.is_err()),
            (
                "status",
                svc.ehr_object(ehr, EhrObject::Status, None).await.is_err(),
            ),
            (
                "document",
                svc.read_composition_raw(ehr, VoId(document), None)
                    .await
                    .is_err(),
            ),
            ("extract", svc.export_ehr(ehr, &Unscoped).await.is_err()),
            ("query of the EHR", asked(&svc, ROWS, Some(ehr)).await == 0),
            ("count of the EHR", asked(&svc, COUNT, Some(ehr)).await == 0),
            ("change feed", told(&svc, ehr).await == 0),
        ];
        for (way, shut) in ways {
            assert_eq!(shut, closed, "{way}");
        }
    }
    let all: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.vo_head h JOIN clinical.ehr e ON e.id = h.ehr_id \
          WHERE h.kind = 'COMPOSITION' AND h.lifecycle_state <> '523' AND e.id <> $1",
    )
    .bind(ehr.0)
    .fetch_one(&db.pool())
    .await
    .expect("the documents count");
    for (query, name) in [(ROWS, "rows"), (COUNT, "count")] {
        assert_eq!(asked(&svc, query, None).await, all, "{name} over all");
    }
}

const ROWS: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
const COUNT: &str = "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c";

/// How many documents `query` finds in `ehr`, or in all of them.
async fn asked(svc: &FerroEhrService, query: &str, ehr: Option<EhrId>) -> i64 {
    let request = AqlQueryRequest {
        ehr_ids: ehr.into_iter().collect(),
        ..AqlQueryRequest::default()
    };
    let answer = svc.execute_aql(query, None, &request).await;
    let answer = answer.expect("it runs").result_set.to_value();
    let answer = answer.expect("it is JSON");
    let rows = answer["rows"].as_array().expect("rows");
    if query == COUNT {
        return rows
            .first()
            .map_or(0, |row| row[0].as_i64().expect("a count"));
    }
    i64::try_from(rows.len()).expect("few")
}

/// The events of `ehr` the change feed serves a reader who has seen none.
async fn told(svc: &FerroEhrService, ehr: EhrId) -> usize {
    grant_reader(svc, "held").await;
    let events = svc
        .outbox_events(OutboxDomain::Clinical, "held", After::Cursor, 1000)
        .await
        .expect("the feed reads")
        .expect("no row is pruned");
    let id = ehr.to_string();
    events
        .iter()
        .filter(|event| {
            event.envelope.get("ehr_id").and_then(|id| id.as_str()) == Some(id.as_str())
        })
        .count()
}

/// How each act of the plan stands, by its object.
fn of_each(plan: &JournalPlan) -> BTreeMap<Uuid, Standing> {
    let acts = plan.stores.iter().flat_map(|store| &store.acts);
    acts.filter_map(|line| Some((line.object_id?, line.standing)))
        .collect()
}

/// The document of `b` went to `a`, which is restricted in the backup, before it and on to a
/// third person after it, who had it restricted; then `a` is erased.
#[tokio::test]
async fn a_document_that_moved_on_after_the_backup_goes_to_whose_it_is() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let [a, _] = &moving.both;
    let last = known(&svc, "C", "NAT-C").await;
    moving.ends(&svc).await;
    svc.restrict_processing(a.ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("restricted");
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    svc.lift_restriction(a.ehr, None).await.expect("lifted");
    let [middle, became] = moved_on(&db, &svc, a.ehr, last.ehr).await;
    restrict(&svc, last.ehr, became).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let in_backup = stands_in(&copy, middle).await;
    assert_eq!(in_backup, Some((a.ehr.0, true)), "the backup has it there");
    let (plan, stands) = replayed_on(&copy, &place, "clinical").await;
    assert_eq!(stands, store::Standing::Even, "the server starts");
    let first = moving.both[1].ehr;
    assert_eq!(
        of_each(&plan),
        BTreeMap::from([
            (a.ehr.0, Standing::Done),
            (last.ehr.0, Standing::Done),
            (first.0, Standing::AlreadyDone),
        ]),
        "the EHR, the one with the mark, and where the document was first"
    );
    assert_eq!(stands_in(&copy, middle).await, None, "the EHR is erased");
    let now = stands_in(&copy, became).await;
    assert_eq!(now, Some((last.ehr.0, true)), "it is where it went");
    assert_eq!(restrictions(&copy, became).await, 1, "restricted as it was");
    let first = left(&copy, &[moving.document]).await.0;
    assert!(first > 0, "what is left of it is another's too");

    plain(&copy)
        .lift_restriction(last.ehr, Some(VoId(became)))
        .await
        .expect("lifted");
    plain(&copy)
        .admin_ehr_delete(last.ehr)
        .await
        .expect("erased");
    assert_eq!(left(&copy, &[moving.document, became]).await, (0, 0));
}

/// The document of `b` went to `a` and on to a third person after the backup, and then `a`
/// was erased. The backup has the document where it was first, and the erasure never reached
/// it: the replay leaves it alone, and no register names it.
#[tokio::test]
async fn a_document_that_was_moved_twice_after_the_backup_is_not_emptied() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    let last = known(&svc, "C", "NAT-C").await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    moved_on(&db, &svc, a.ehr, last.ehr).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let (plan, stands) = replayed_on(&copy, &place, "clinical").await;
    assert_eq!(stands, store::Standing::Even, "the server starts");
    let acts = of_each(&plan);
    assert_eq!(acts.get(&a.ehr.0), Some(&Standing::Done), "{acts:?}");
    let now = stands_in(&copy, moving.document).await;
    assert_eq!(now, Some((b.ehr.0, true)), "{acts:?}");
    let registered: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.document_deletion")
        .fetch_one(&copy.pool())
        .await
        .expect("the register reads");
    assert_eq!(registered, 0);
}

/// The document was written in the erased record itself and moved out of it after the backup,
/// into a record that is closed and under a restriction as a whole.
#[tokio::test]
async fn a_document_that_left_the_erased_record_after_the_backup_is_kept() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    svc.restrict_processing(a.ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("restricted");
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    svc.lift_restriction(a.ehr, None).await.expect("lifted");
    moving.ends(&svc).await;
    let became: String = sqlx::query_scalar("SELECT moved_to FROM clinical.undone_merge_decision")
        .fetch_one(&db.pool())
        .await
        .expect("the move");
    svc.admin_ehr_delete(b.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let done = restored(&copy, &place, "clinical").await;
    assert_eq!(done, [Standing::Done, Standing::Done], "the EHR, the lift");
    assert_eq!(stands_in(&copy, moving.document).await, None);
    let now = stands_in(&copy, document(&became)).await;
    assert_eq!(now, Some((a.ehr.0, true)));
}

/// Its move had stopped after the copy when the record it left was erased: the copy is the
/// other person's by then, and the line of the erased record says so.
#[tokio::test]
async fn a_document_whose_move_stopped_after_its_copy_is_kept() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.stops(&db, &svc).await;
    let became: String = sqlx::query_scalar("SELECT moved_to FROM clinical.undone_merge_decision")
        .fetch_one(&db.pool())
        .await
        .expect("the move");
    svc.admin_ehr_delete(b.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;
    let kept = Some((a.ehr.0, true));
    assert_eq!(stands_in(&db, document(&became)).await, kept, "at first");

    let done = restored(&copy, &place, "clinical").await;
    assert_eq!(done, [Standing::Done], "the EHR");
    assert_eq!(stands_in(&copy, moving.document).await, None);
    let now = stands_in(&copy, document(&became)).await;
    assert_eq!(now, kept, "after the restore");
}

/// The record it went to was opened after the backup, so it is lost, and the document is
/// not: it stays in the erased record, which nobody is shown, and the plan names it.
#[tokio::test]
async fn a_document_whose_record_the_backup_lacks_is_held_and_named() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let [a, _] = &moving.both;
    moving.ends(&svc).await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    let last = known(&svc, "C", "NAT-C").await;
    let [middle, _] = moved_on(&db, &svc, a.ehr, last.ehr).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let (plan, stands) = replayed_on(&copy, &place, "clinical").await;
    let first = moving.both[1].ehr;
    assert_eq!(
        of_each(&plan),
        BTreeMap::from([
            (a.ehr.0, Standing::ByHand),
            (first.0, Standing::AlreadyDone)
        ])
    );
    let mut acts = plan.stores[0].acts.iter();
    let line = acts.find(|line| line.object_id == Some(a.ehr.0));
    let line = line.expect("the line of the erased record");
    assert_eq!(line.documents_of_others, Some(vec![middle]), "it is named");
    assert!(line.to_do.is_some(), "a person is told what to do");
    assert_eq!(
        stands,
        store::Standing::Held { ehrs: 1 },
        "the server says so"
    );
    held(&copy, a.ehr, middle).await;

    // What a person does then, in this order and in no other.
    let svc = plain(&copy);
    let store = crate::journal_replay::opened(&pool_of(&copy, "clinical"), &place, "clinical");
    let refused = svc.lift_restriction(a.ehr, None).await;
    assert!(
        matches!(&refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    let refused = svc.admin_ehr_delete(a.ehr).await;
    assert!(
        matches!(&refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    svc.close_journal_acts(
        &crate::pmir_operator::operator(),
        std::slice::from_ref(&store),
        &[line.id],
        Reason::ByHandNext,
    )
    .await
    .expect("closed");
    store.copy().await.expect("copied");
    assert_eq!(
        store.standing().await.expect("compares"),
        store::Standing::Even
    );
    svc.lift_restriction(a.ehr, None).await.expect("lifted");
    let left = store.still_held().await.expect("counted");
    assert_eq!(left, 1, "closed and lifted, it is still to be erased");
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    store.copy().await.expect("copied");
    assert_eq!(store.still_held().await.expect("counted"), 0, "it is gone");
    let lines = journal(&place, "clinical").read(1).expect("it reads");
    let mut acts = lines.iter().filter_map(|line| line.sealed.as_ref());
    let newest = acts.rfind(|act| act.object == a.ehr.0);
    let went: Vec<Uuid> = newest
        .expect("its line")
        .state
        .moved_on()
        .iter()
        .map(|moved| moved.document)
        .collect();
    assert_eq!(went, [middle], "the next restore knows of it too");
}

/// An act that is owed and not held keeps the server down, also beside one that is held.
#[tokio::test]
async fn a_held_record_without_its_restriction_is_owed() {
    let mut db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    moving.ends(&svc).await;
    let a = moving.both[0].ehr;
    let place = Place::new();
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let pool = pool_of(&copy, "clinical");
    lost(&pool, &journal(&place, "clinical"), vec![gone(a.0)]).await;
    let (_, stands) = replayed_on(&copy, &place, "clinical").await;
    assert_eq!(stands, store::Standing::Held { ehrs: 1 });
    let store = crate::journal_replay::opened(&pool, &place, "clinical");
    for sql in [
        "UPDATE clinical.ehr SET restricted_at = NULL WHERE id = $1",
        "UPDATE clinical.withdrawal SET held = false WHERE object_id = $1",
    ] {
        sqlx::query(sql)
            .bind(a.0)
            .execute(&copy.pool())
            .await
            .expect(sql);
        let stands = store.standing().await.expect("compares");
        assert_eq!(stands, store::Standing::Owed { acts: 1 }, "{sql}");
        sqlx::query("UPDATE clinical.ehr SET restricted_at = now() WHERE id = $1")
            .bind(a.0)
            .execute(&copy.pool())
            .await
            .expect("restricted again");
    }
}

/// A replay on a backup of `svc`'s store, from a journal of v6.0.0-rc21, whose line of the
/// erased `ehr` does not say what had moved on from it.
async fn by_a_line_of_rc21(
    db: &mut testkit::TestDb,
    svc: FerroEhrService,
    ehr: EhrId,
) -> (testkit::TestDb, Standing, Option<Vec<Uuid>>) {
    let place = Place::new();
    begun(&pool_of(db, "clinical"), &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let pool = pool_of(&copy, "clinical");
    lost(&pool, &journal(&place, "clinical"), vec![gone(ehr.0)]).await;
    let (plan, _) = replayed_on(&copy, &place, "clinical").await;
    let line = &plan.stores[0].acts[0];
    let answer = (line.standing, line.documents_of_others.clone());
    (copy, answer.0, answer.1)
}

#[tokio::test]
async fn a_line_of_rc21_holds_a_record_a_document_was_moved_to() {
    let mut db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    moving.ends(&svc).await;
    let became: String = sqlx::query_scalar("SELECT moved_to FROM clinical.undone_merge_decision")
        .fetch_one(&db.pool())
        .await
        .expect("the move");
    let a = moving.both[0].ehr;
    let (copy, standing, named) = Box::pin(by_a_line_of_rc21(&mut db, svc, a)).await;
    assert_eq!(standing, Standing::ByHand);
    assert_eq!(named, Some(vec![document(&became)]));
    held(&copy, a, document(&became)).await;
}

/// v6.0.0-rc21 erased the record and with it what had moved on from it. A journal that is
/// begun anew, as for another key, does not say that nothing had.
#[tokio::test]
async fn a_line_written_anew_of_what_rc21_erased_says_that_nobody_knows() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    let b = moving.both[1].ehr;
    svc.admin_ehr_delete(b).await.expect("erased");
    for sql in RC21_LEAVES {
        sqlx::query(*sql).execute(&db.pool()).await.expect(sql);
    }
    let anew = Place::new();
    let store = crate::journal_replay::opened(&pool_of(&db, "clinical"), &anew, "clinical");
    store.begin_anew().await.expect("begun anew");
    store.copy().await.expect("copied");

    let stores = [crate::journal_replay::opened(
        &pool_of(&copy, "clinical"),
        &anew,
        "clinical",
    )];
    let svc = plain(&copy);
    let plan = svc.journal_plan(&stores).await.expect("the plan");
    let digest = plan.digest().expect("a digest");
    let by = crate::pmir_operator::operator();
    let applied = Box::pin(svc.apply_journal(&by, &stores, &digest, plan.has_gap())).await;
    let applied = applied.expect("applied");
    let line = applied.stores[0]
        .acts
        .iter()
        .find(|line| line.object_id == Some(b.0))
        .expect("the line of the erased record");
    assert_eq!(line.standing, Standing::ByHand);
    let stands = stores[0].standing().await.expect("compares");
    assert_eq!(stands, store::Standing::Held { ehrs: 1 });
    held(&copy, b, moving.document).await;

    // Whoever keeps the record as it is has nothing left to do.
    svc.close_journal_acts(&by, &stores, &[line.id], Reason::ChangedSince)
        .await
        .expect("closed");
    assert_eq!(stores[0].still_held().await.expect("counted"), 0);
}

/// What v6.0.0-rc21 leaves of an erased EHR: its row in the register, and no move.
const RC21_LEAVES: &[&str] = &[
    "DELETE FROM clinical.undone_merge_decision",
    "UPDATE clinical.ehr_deletion SET moves_named = false",
];

/// The merge was undone before the backup and nobody had decided on its documents, or it
/// still stood: a document in either record may have moved since.
#[tokio::test]
async fn a_line_of_rc21_holds_a_record_of_a_merge_nobody_decided_on() {
    for undone in [true, false] {
        let mut db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        let both = crate::pmir_no_holder::announced(&svc).await;
        merge(&svc, &both).await;
        let written = document(&write(&svc, both[1].ehr, "Written For The Other").await);
        if undone {
            undo(&svc, &both).await;
        }
        let b = both[1].ehr;
        let (copy, standing, named) = Box::pin(by_a_line_of_rc21(&mut db, svc, b)).await;
        assert_eq!(standing, Standing::ByHand, "undone: {undone}");
        assert_eq!(named, Some(Vec::new()), "undone: {undone}");
        held(&copy, b, written).await;
    }
}

/// The line of the EHR alone empties the document where it was moved from, and the replay
/// writes the line the document lacks: a second loss with an older backup brings it back in
/// no record.
#[tokio::test]
async fn a_replay_writes_a_line_for_a_document_it_empties() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let before = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    drop(svc);
    let moved = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    svc.admin_ehr_delete(moving.both[0].ehr)
        .await
        .expect("erased");
    sqlx::query("DELETE FROM clinical.withdrawal_note WHERE object_id = $1")
        .bind(moving.document)
        .execute(&db.pool())
        .await
        .expect("the note goes");
    journalled(&db, &place, "clinical").await;

    for copy in [&moved, &before] {
        let done = restored(copy, &place, "clinical").await;
        assert!(done.contains(&Standing::Done), "{done:?}");
        assert_eq!(left(copy, &[moving.document]).await, (0, 0), "{done:?}");
    }
}
