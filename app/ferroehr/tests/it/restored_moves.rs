// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A replay after a restore takes no other person's document with an erased record (#8711):
//! a document that moved on from it after the backup goes to the record it was in, and where
//! that cannot be, or no line says it, the erased record is held under a restriction and a
//! person is told. No openEHR spec governs a restore or a move: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::withdrawals::store::Standing as Compared;
use uuid::Uuid;

use crate::journal_replay::{begun, gone, journal, lost, standings};
use crate::pmir_no_holder::known;
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{document, merge, undo, write};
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

/// `ehr` is there, under a restriction as a whole, and shows `document` to nobody.
async fn held(db: &testkit::TestDb, ehr: EhrId, document: Uuid) {
    assert_eq!(whole(db, ehr).await, 1, "it is held");
    let stands = stands_in(db, document).await;
    assert_eq!(stands, Some((ehr.0, true)), "the document is kept");
    let read = plain(db)
        .read_composition_raw(ehr, VoId(document), None)
        .await;
    assert!(read.is_err(), "nobody reads it");
}

/// The document of `b` went to `a` before the backup and on to a third person after it, who
/// had it restricted; then `a` is erased.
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
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    let [middle, became] = moved_on(&db, &svc, a.ehr, last.ehr).await;
    restrict(&svc, last.ehr, became).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let in_backup = stands_in(&copy, middle).await;
    assert_eq!(in_backup, Some((a.ehr.0, true)), "the backup has it there");
    let done = restored(&copy, &place, "clinical").await;
    assert_eq!(done, [Standing::Done, Standing::Done], "the EHR, the mark");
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
    assert_eq!(standings(&plan), [Standing::ByHand]);
    let line = &plan.stores[0].acts[0];
    assert_eq!(line.documents_of_others, Some(vec![middle]), "it is named");
    assert!(line.to_do.is_some(), "a person is told what to do");
    assert!(
        matches!(stands, Compared::Owed { acts: 1 }),
        "the server does not start in silence: {stands:?}"
    );
    held(&copy, a.ehr, middle).await;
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
