// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was erased does not come back with a backup (GDPR Art. 17): the backup is a copy of
//! the database, the lost server goes on and its journal of withdrawals with it, and the
//! copy is replayed from that journal. A document that was moved to another record before
//! or after the backup (#8711), an EHR and a party (#8721) and a patient of the identity
//! feed (#8696) that were made and erased after it. No openEHR spec governs a restore or a
//! physical deletion: our own design.

use ferroehr::db::domain::DomainPools;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::service::admin::recovery::journal::JournalPlan;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::withdrawals::store::Store;
use openehr_rm::prelude::Extract;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::extract_parties::{anyone, extract_of, party};
use crate::fixtures::{seed_extract_ehr, uid, uv};
use crate::journal_replay::{begun, journal, opened, replayed, standings};
use crate::operator_acts::{drained, recording};
use crate::pmir_erased::erase_the_one;
use crate::pmir_no_holder::{Known, announced, applied, known};
use crate::pmir_person::{Patient, reopened, states, versions};
use crate::pmir_refusals::{consumer, receive};
use crate::pmir_undone::{
    allow_deletions, delete, document, merge, refuse_deletions, relocate, review, undo, write,
};
use crate::policy_fixtures::create;
use crate::recovery_replay::{erased, replayed_from_records};
use crate::withdrawals::Place;

const THEIRS: &str = "Written For The Other";

/// A server over `db` without an identity feed, as the one that replays.
pub(crate) fn plain(db: &testkit::TestDb) -> FerroEhrService {
    FerroEhrService::new(&DomainPools::from_shared(&db.pool()))
        .with_ehr_index(EhrIndexProvider::Local)
}

/// Copies what the lost server did last to the journal in `place`.
pub(crate) async fn journalled(db: &testkit::TestDb, place: &Place, name: &'static str) {
    let pool = pool_of(db, name);
    opened(&pool, place, name).copy().await.expect("copied");
}

pub(crate) fn pool_of(db: &testkit::TestDb, name: &str) -> PgPool {
    let pools = DomainPools::from_shared(&db.pool());
    if name == "party" {
        pools.party
    } else {
        pools.clinical
    }
}

/// Replays the journal of `name` on the backup `db`, which leaves nothing; how each act
/// stands then.
pub(crate) async fn restored(
    db: &testkit::TestDb,
    place: &Place,
    name: &'static str,
) -> Vec<Standing> {
    let (plan, left) = replayed_on(db, place, name).await;
    assert_eq!(
        left,
        ferroehr::withdrawals::store::Standing::Even,
        "the server starts"
    );
    standings(&plan)
}

/// Replays the journal of `name` on the backup `db`; the plan it carried out, and how the
/// store and the journal stand to each other then.
pub(crate) async fn replayed_on(
    db: &testkit::TestDb,
    place: &Place,
    name: &'static str,
) -> (JournalPlan, ferroehr::withdrawals::store::Standing) {
    let stores: [Store; 1] = [opened(&pool_of(db, name), place, name)];
    let standing = stores[0].standing().await.expect("the two compare");
    assert!(
        matches!(
            standing,
            ferroehr::withdrawals::store::Standing::Restored { .. }
        ),
        "{standing:?}"
    );
    let plan = Box::pin(replayed(&plain(db), &stores)).await;
    let left = stores[0].standing().await.expect("the two compare");
    (plan, left)
}

/// The versions of `documents` that hold content, and those whose head says they stand.
pub(crate) async fn left(db: &testkit::TestDb, documents: &[Uuid]) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM clinical.version \
                  WHERE vo_id = ANY ($1) AND body IS NOT NULL) \
              + (SELECT count(*) FROM clinical.node WHERE vo_id = ANY ($1)), \
                (SELECT count(*) FROM clinical.vo_head \
                  WHERE vo_id = ANY ($1) AND lifecycle_state <> '523')",
    )
    .bind(documents)
    .fetch_one(&db.pool())
    .await
    .expect("the versions read")
}

/// Closes the contents of `ehr`, as RM ehr master04 §EHR Active Status has it.
async fn deactivate(svc: &FerroEhrService, ehr: EhrId) {
    let held = svc.ehr_object(ehr, EhrObject::Status, None).await;
    let mut status = held.expect("the status").body;
    let preceding = uid(&status).to_owned();
    status.as_object_mut().expect("an object").remove("uid");
    status["is_modifiable"] = json!(false);
    Box::pin(svc.replace_ehr_status(ehr, uv(&status, "251", Some(&preceding))))
        .await
        .expect("the EHR is closed");
}

/// Restricts the processing of `document` in `ehr`.
pub(crate) async fn restrict(svc: &FerroEhrService, ehr: EhrId, document: Uuid) {
    svc.restrict_processing(ehr, Some(VoId(document)), "gdpr-18-1-c", None)
        .await
        .expect("restricted");
}

/// The restrictions of processing in force on `document`.
pub(crate) async fn restrictions(db: &testkit::TestDb, document: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.restriction WHERE vo_id = $1 AND lifted_at IS NULL",
    )
    .bind(document)
    .fetch_one(&db.pool())
    .await
    .expect("the register reads")
}

/// Two patients, a document of `a` in the record of `b`, and how far its move came.
pub(crate) struct Moving {
    pub(crate) both: [Known; 2],
    pub(crate) document: Uuid,
}

impl Moving {
    /// The document is written while the two are merged, which is undone.
    pub(crate) async fn undone(svc: &FerroEhrService) -> Self {
        let both = announced(svc).await;
        merge(svc, &both).await;
        let written = write(svc, both[1].ehr, THEIRS).await;
        undo(svc, &both).await;
        let document = document(&written);
        Self { both, document }
    }

    /// Its move stops after the copy.
    pub(crate) async fn stops(&self, db: &testkit::TestDb, svc: &FerroEhrService) {
        let open = review(svc).await;
        refuse_deletions(db).await;
        relocate(svc, &open, &[self.document], false)
            .await
            .expect_err("the move stops after its copy");
        allow_deletions(db).await;
    }

    pub(crate) async fn ends(&self, svc: &FerroEhrService) {
        let open = review(svc).await;
        relocate(svc, &open, &[self.document], false)
            .await
            .expect("it is moved");
    }
}

/// When the backup is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backup {
    /// Before the move, where nothing ties the document to the other record.
    Undone,
    /// The same, with a restriction on the document in a record that is closed.
    UndoneAndHeld,
    /// When the document stood in both records.
    HalfWay,
    /// The same, with a restriction on the document, whose line the journal lacks.
    HalfWayAndHeld,
    /// Once the document was moved.
    Moved,
    /// The same, with a restriction on what is left where it was, and no line of it either.
    MovedAndHeld,
}

impl Backup {
    /// Whether the document was copied by then.
    fn copied(self) -> bool {
        !matches!(self, Self::Undone | Self::UndoneAndHeld)
    }

    /// Whether the move had ended by then.
    fn moved(self) -> bool {
        matches!(self, Self::Moved | Self::MovedAndHeld)
    }

    /// Whether the line of the EHR alone reaches the document.
    fn without_its_line(self) -> bool {
        matches!(self, Self::HalfWayAndHeld | Self::MovedAndHeld)
    }

    /// Whether the document was under a restriction by then.
    fn held(self) -> bool {
        matches!(
            self,
            Self::UndoneAndHeld | Self::HalfWayAndHeld | Self::MovedAndHeld
        )
    }
}

/// The record a document was moved to is erased after the backup, which is replayed and,
/// where it is lost again, replayed once more.
async fn erased_after(backup: Backup) {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let theirs = [moving.document];
    let b = moving.both[1].ehr;
    if backup.copied() {
        moving.stops(&db, &svc).await;
    }
    if backup.moved() {
        moving.ends(&svc).await;
    }
    if backup.held() {
        restrict(&svc, b, moving.document).await;
    }
    if backup == Backup::UndoneAndHeld {
        deactivate(&svc, b).await;
    }
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let mut copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    if backup.held() {
        svc.lift_restriction(b, Some(VoId(moving.document)))
            .await
            .expect("lifted");
    }
    if backup == Backup::UndoneAndHeld {
        reactivated(&db, b).await;
    }
    if !backup.moved() {
        moving.ends(&svc).await;
    }
    svc.admin_ehr_delete(moving.both[0].ehr)
        .await
        .expect("erased");
    assert_eq!(left(&db, &theirs).await, (0, 0), "{backup:?}: at first");
    if backup.without_its_line() {
        let noted = sqlx::query("DELETE FROM clinical.withdrawal_note WHERE object_id = $1")
            .bind(moving.document)
            .execute(&db.pool())
            .await
            .expect("the note goes");
        assert_eq!(noted.rows_affected(), 1, "{backup:?}");
    }
    journalled(&db, &place, "clinical").await;
    if backup.held() {
        // The other person asks for a restriction of the whole record after the erasure. The
        // line comes after that of the erasure, so one of the two is in force all the time
        // the replay tries.
        svc.restrict_processing(b, None, "gdpr-18-1-a", None)
            .await
            .expect("restricted");
        journalled(&db, &place, "clinical").await;
        let lines = journal(&place, "clinical").read(1).expect("it reads");
        let last = lines
            .iter()
            .filter_map(|line| line.sealed.as_ref())
            .next_back();
        assert_eq!(last.map(|act| act.object), Some(b.0), "{backup:?}");
    }

    let again = copy.backup().await.expect("the backup stays");
    for (time, copy) in [("once", &copy), ("twice", &again)] {
        assert_eq!(
            restrictions(copy, moving.document).await,
            i64::from(backup.held()),
            "{backup:?}: {time}"
        );
        if !backup.moved() {
            let (held, _) = left(copy, &theirs).await;
            assert!(held > 0, "{backup:?}: the backup holds the document");
        }
        let done = restored(copy, &place, "clinical").await;
        assert!(!done.contains(&Standing::Failed), "{backup:?}: {done:?}");
        assert!(!done.contains(&Standing::ByHand), "{backup:?}: {done:?}");
        assert_eq!(left(copy, &theirs).await, (0, 0), "{backup:?}: {time}");
        let read = plain(copy)
            .read_composition_raw(b, VoId(moving.document), None)
            .await;
        let shown = read.ok().and_then(|read| read.into_value_response().ok());
        let shown = shown.filter(|shown| !shown.body.is_null());
        assert!(shown.is_none(), "{backup:?}: nobody reads it, {shown:?}");
    }
}

/// Opens the contents of `ehr` again.
async fn reactivated(db: &testkit::TestDb, ehr: EhrId) {
    let svc = plain(db);
    let held = svc.ehr_object(ehr, EhrObject::Status, None).await;
    let mut status = held.expect("the status").body;
    let preceding = uid(&status).to_owned();
    status.as_object_mut().expect("an object").remove("uid");
    status["is_modifiable"] = json!(true);
    Box::pin(svc.replace_ehr_status(ehr, uv(&status, "251", Some(&preceding))))
        .await
        .expect("the EHR is open");
}

#[tokio::test]
async fn a_backup_from_before_a_move_keeps_nothing_of_the_erased_record() {
    Box::pin(erased_after(Backup::Undone)).await;
}

/// The erasure was decided before the backup came back, so what holds one back by then does
/// not hold back the replay.
#[tokio::test]
async fn a_replay_erases_what_the_backup_has_restricted_or_closed() {
    Box::pin(erased_after(Backup::UndoneAndHeld)).await;
}

#[tokio::test]
async fn a_backup_from_the_middle_of_a_move_keeps_nothing_of_the_erased_record() {
    Box::pin(erased_after(Backup::HalfWay)).await;
}

#[tokio::test]
async fn a_backup_from_after_a_move_keeps_nothing_of_the_erased_record() {
    Box::pin(erased_after(Backup::Moved)).await;
}

#[tokio::test]
async fn a_replay_erases_a_half_moved_document_the_backup_has_restricted() {
    Box::pin(erased_after(Backup::HalfWayAndHeld)).await;
}

#[tokio::test]
async fn a_replay_erases_a_moved_document_the_backup_has_restricted() {
    Box::pin(erased_after(Backup::MovedAndHeld)).await;
}

/// The records of the audit repository do not say whether a document a move brought there
/// went on to a third person, so the record is held and a person is told.
#[tokio::test]
async fn a_replay_without_a_journal_holds_a_record_a_document_was_moved_to() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    moving.ends(&svc).await;
    restrict(&svc, b.ehr, moving.document).await;
    let (before, _) = left(&db, &[moving.document]).await;
    let records = [erased(jiff::Timestamp::now(), a.ehr)];
    let (_, applied) = Box::pin(replayed_from_records(&svc, &records)).await;
    let done: Vec<Standing> = applied.acts.iter().map(|act| act.standing).collect();
    assert_eq!(done, [Standing::ByHand], "{applied:?}");
    assert!(
        applied.acts.iter().all(|act| act.to_do.is_some()),
        "{applied:?}"
    );
    assert_eq!(crate::restored_moves::whole(&db, a.ehr).await, 1, "held");
    assert_eq!(left(&db, &[moving.document]).await.0, before, "kept");
}

/// An EHR no merge touched is erased from those records whatever restriction it is under.
#[tokio::test]
async fn a_replay_without_a_journal_erases_a_restricted_ehr() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let one = known(&svc, "A", "NAT-A").await;
    let written = document(&write(&svc, one.ehr, THEIRS).await);
    restrict(&svc, one.ehr, written).await;
    let records = [erased(jiff::Timestamp::now(), one.ehr)];
    let (_, applied) = Box::pin(replayed_from_records(&svc, &records)).await;
    let done: Vec<Standing> = applied.acts.iter().map(|act| act.standing).collect();
    assert_eq!(done, [Standing::Done], "{applied:?}");
    assert_eq!(left(&db, &[written]).await, (0, 0));
}

/// The tombstones of `document` in the change feed, which name no EHR: one with an `ehr_id`
/// says that the whole EHR is gone.
pub(crate) async fn told_of(db: &testkit::TestDb, document: Uuid) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT envelope FROM clinical.event_outbox \
          WHERE envelope ->> 'event' = 'erase' AND envelope ->> 'vo_id' = $1",
    )
    .bind(document.to_string())
    .fetch_all(&db.pool())
    .await
    .expect("the feed reads")
}

/// A move stopped after its copy, and the record it went to is erased: the document stands
/// deleted and empty where it was, also in a closed EHR, the change feed is told, and the
/// access log of that EHR says what was done and that the EHR was closed.
#[tokio::test]
async fn an_erasure_beside_a_move_that_stopped_leaves_nothing_in_the_first_record() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, trail) = recording(consumer(&db, true).await, &pool).await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    let own = write(&svc, b.ehr, "Of This Patient").await;
    moving.stops(&db, &svc).await;
    deactivate(&svc, b.ehr).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(left(&db, &[moving.document]).await, (0, 0));
    assert_eq!(left(&db, &[document(&own)]).await.1, 1, "their own stands");
    let told = told_of(&db, moving.document).await;
    let [told] = told.as_slice() else {
        panic!("one tombstone: {told:?}");
    };
    assert_eq!(told["ehr_id"], Value::Null, "the EHR itself stands");
    assert_eq!(told["versions"][0]["change_type"], json!("erase"));
    drained(svc, trail).await;
    let noted: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT ehr_id::text, action FROM audit.access_trail WHERE resource_id = $1",
    )
    .bind(format!(
        "moved-document-erase-in-inactive-ehr:{}",
        moving.document
    ))
    .fetch_all(&pool)
    .await
    .expect("the access records");
    assert_eq!(noted.len(), 1, "{noted:?}");
    assert_eq!(noted[0].0, Some(b.ehr.to_string()));
}

/// GDPR Art. 18(1)(c): the person may need the data for a legal claim, so the erasure is
/// refused as a whole until somebody lifts the restriction.
async fn waits_for_a_restriction(ends: bool, whole_ehr: bool) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let [a, b] = &moving.both;
    moving.stops(&db, &svc).await;
    if ends {
        moving.ends(&svc).await;
    }
    let held = (!whole_ehr).then_some(VoId(moving.document));
    svc.restrict_processing(b.ehr, held, "gdpr-18-1-c", None)
        .await
        .expect("restricted");
    let before = left(&db, &[moving.document]).await;
    assert!(before.0 > 0, "the first record holds content");

    let refused = svc.admin_ehr_delete(a.ehr).await.expect_err("refused");
    let ServiceError::Conflict(refusal) = &refused else {
        panic!("a conflict: {refused:?}");
    };
    for part in [
        moving.document.to_string(),
        b.ehr.to_string(),
        "admin/restriction/lift".to_owned(),
    ] {
        assert!(refusal.message.contains(&part), "{}", refusal.message);
    }
    assert_eq!(
        left(&db, &[moving.document]).await,
        before,
        "nothing is removed"
    );
    let known = svc.admin_ehr_existence(&[a.ehr]).await.expect("reads");
    assert!(
        matches!(known.as_slice(), [(_, Existence::Exists)]),
        "the EHR stands: {known:?}"
    );

    svc.lift_restriction(b.ehr, held).await.expect("lifted");
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    assert_eq!(
        left(&db, &[moving.document]).await,
        (0, 0),
        "nothing is left once it is lifted"
    );
}

#[tokio::test]
async fn an_erasure_waits_for_a_restriction_on_a_document_that_did_not_move_yet() {
    Box::pin(waits_for_a_restriction(false, false)).await;
}

#[tokio::test]
async fn an_erasure_waits_for_a_restriction_on_a_document_that_moved() {
    Box::pin(waits_for_a_restriction(true, false)).await;
}

#[tokio::test]
async fn an_erasure_waits_for_a_restriction_on_the_ehr_a_document_moved_from() {
    Box::pin(waits_for_a_restriction(true, true)).await;
}

/// Moves the document of `moving` on from the record of the first patient to `to`, as the
/// undoing of a second merge does; the copy in the middle, and what it became.
pub(crate) async fn moved_on(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    a: EhrId,
    to: EhrId,
) -> [Uuid; 2] {
    let middle: String = sqlx::query_scalar("SELECT moved_to FROM clinical.undone_merge_decision")
        .fetch_one(&db.pool())
        .await
        .expect("the move");
    let last = write(svc, to, THEIRS).await;
    delete(
        svc,
        a,
        &middle,
        &format!("Moved after an undone merge to {last}."),
    )
    .await;
    sqlx::query(
        "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                reason, decided_by, done_at, to_ehr_id, moved_from, moved_to) \
         VALUES ($1, $2, $3, 'move', 'theirs', 'operator', now(), $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(a.0)
    .bind(document(&middle))
    .bind(to.0)
    .bind(&middle)
    .bind(&last)
    .execute(&db.pool())
    .await
    .expect("the second move");
    [document(&middle), document(&last)]
}

/// The document went over two records before the last one was erased.
#[tokio::test]
async fn an_erasure_after_two_moves_leaves_nothing_in_either_record() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let last = known(&svc, "C", "NAT-C").await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    let [middle, _] = moved_on(&db, &svc, moving.both[0].ehr, last.ehr).await;
    svc.admin_ehr_delete(last.ehr).await.expect("erased");
    assert_eq!(left(&db, &[moving.document, middle]).await, (0, 0));

    journalled(&db, &place, "clinical").await;
    let done = restored(&copy, &place, "clinical").await;
    assert!(!done.contains(&Standing::Failed), "{done:?}");
    assert_eq!(left(&copy, &[moving.document, middle]).await, (0, 0));
}

/// The document went on to a third person before the one in the middle was erased: it is the
/// third one's, so what stands of it elsewhere stays, also after a restore of a backup from
/// before the moves. It goes with the third one's record.
#[tokio::test]
async fn an_erasure_takes_no_document_that_moved_on_to_another_person() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let last = known(&svc, "C", "NAT-C").await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    let [middle, _] = moved_on(&db, &svc, moving.both[0].ehr, last.ehr).await;
    svc.admin_ehr_delete(moving.both[0].ehr)
        .await
        .expect("erased");
    assert!(left(&db, &[moving.document]).await.0 > 0, "it is another's");
    let to: Vec<Uuid> =
        sqlx::query_scalar("SELECT to_ehr_id FROM clinical.undone_merge_decision WHERE vo_id = $1")
            .bind(moving.document)
            .fetch_all(&db.pool())
            .await
            .expect("the move");
    assert_eq!(to, [last.ehr.0], "the move names whose it is");

    journalled(&db, &place, "clinical").await;
    let done = restored(&copy, &place, "clinical").await;
    assert!(!done.contains(&Standing::Failed), "{done:?}");
    assert_eq!(left(&copy, &[moving.document]).await.1, 1, "it stands");

    svc.admin_ehr_delete(last.ehr).await.expect("erased");
    assert_eq!(left(&db, &[moving.document, middle]).await, (0, 0));
}

/// An EHR and a party that were made and erased after the backup: the registers hold them
/// after the replay with the time of their lines, and an extract brings neither back.
#[tokio::test]
async fn what_was_made_and_erased_after_the_backup_is_not_imported_again() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    for name in ["clinical", "party"] {
        begun(&pool_of(&db, name), &place, name).await;
    }
    let copy = db.backup().await.expect("a backup");
    let svc = plain(&db);
    let (ehr, _) = seed_extract_ehr(&svc).await;
    let extract = svc.export_ehr(ehr, &Unscoped).await.expect("exported");
    let (person, _) = create(&svc, PartyKind::Person, &anyone())
        .await
        .expect("the person commits");
    svc.admin_ehr_delete(ehr).await.expect("erased");
    svc.physical_party_delete(person).await.expect("erased");
    for (name, erased) in [("clinical", ehr.0), ("party", person.0)] {
        journalled(&db, &place, name).await;
        restored(&copy, &place, name).await;
        let line = journal(&place, name).read(1).expect("the journal reads");
        let line = line
            .iter()
            .rfind(|line| line.sealed.as_ref().is_some_and(|act| act.object == erased))
            .expect("its line");
        let sql = if name == "party" {
            "SELECT deleted_at FROM party.party_deletion WHERE vo_id = $1"
        } else {
            "SELECT deleted_at FROM clinical.ehr_deletion WHERE ehr_id = $1"
        };
        let at: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(sql)
            .bind(erased)
            .fetch_optional(&copy.pool())
            .await
            .expect("the register reads");
        let at = at.expect("the register holds it").to_jiff();
        assert_eq!(at.as_microsecond(), line.open.at.as_microsecond(), "{name}");
    }

    let svc = plain(&copy);
    let carried: Extract = openehr_its::json::from_canonical_value(&extract).expect("an extract");
    let imported = svc.import_ehr(None, carried, &Unscoped).await;
    assert!(
        matches!(imported, Err(ServiceError::Conflict(_))),
        "{imported:?}"
    );
    let other = crate::fixtures::create_ehr(&svc).await;
    let carried = extract_of(&[party(person.0, &anyone())]);
    let imported = Box::pin(svc.import_ehr_extract(other, carried, &Unscoped)).await;
    assert!(
        matches!(imported, Err(ServiceError::Conflict(_))),
        "{imported:?}"
    );
}

/// The Registry goes on to announce a patient whose PERSON the feed made and somebody
/// erased after the backup. The journal names the patient by a digest and not by the
/// Registry's id.
#[tokio::test]
async fn the_feed_makes_no_person_that_was_made_and_erased_after_the_backup() {
    Box::pin(erased_since(false)).await;
}

/// The same for a patient the feed knew without a pseudonym when the backup was made.
#[tokio::test]
async fn the_feed_makes_no_person_of_a_patient_it_knew_before_the_backup() {
    Box::pin(erased_since(true)).await;
}

/// The feed makes a PERSON of a patient after the backup, who was `announced` to it before,
/// and somebody erases them.
async fn erased_since(announced: bool) {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = crate::pmir_person::consumer(&db).await;
    let patient = Patient::registered(&svc).await;
    begun(&pool_of(&db, "party"), &place, "party").await;
    if announced {
        receive(&svc, "before", &[states(&patient.pix, &["NAT-A"], &[])]).await;
        applied(&svc).await;
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM party.pmir_identity")
        .fetch_one(&db.pool())
        .await
        .expect("the patients count");
    assert_eq!(known, i64::from(announced), "the backup knows the patient");
    journalled(&db, &place, "party").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let stated = || [states(&patient.pix, &["NAT-A"], &[&patient.pseudonym])];
    let svc = reopened(&db).await;
    receive(&svc, "first", &stated()).await;
    applied(&svc).await;
    assert_eq!(versions(&db).await, 1, "the feed makes them");
    erase_the_one(&db, &svc).await;
    journalled(&db, &place, "party").await;
    let lines = journal(&place, "party").read(1).expect("the journal reads");
    let registry: Uuid = patient.pix.parse().expect("the id is a UUID here");
    assert!(
        !lines.iter().any(|line| line
            .sealed
            .as_ref()
            .is_some_and(|act| act.object == registry)),
        "no line holds the id of the Registry"
    );

    restored(&copy, &place, "party").await;
    let svc = reopened(&copy).await;
    for id in ["second", "third"] {
        receive(&svc, id, &stated()).await;
        applied(&svc).await;
        assert_eq!(versions(&copy).await, 0, "{id} makes no PERSON");
    }
}

/// An erased document leaves no line twice: a store that stands even has nothing to copy.
#[tokio::test]
async fn a_moved_document_has_one_line_of_its_own() {
    let db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    let store = begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    moving.ends(&svc).await;
    store.copy().await.expect("copied");
    svc.admin_ehr_delete(moving.both[0].ehr)
        .await
        .expect("erased");
    assert_eq!(store.copy().await.expect("copied"), 3, "both EHRs and it");
    let lines = journal(&place, "clinical").read(1).expect("it reads");
    let named = lines.iter().filter_map(|line| line.sealed.as_ref());
    let named: Vec<&str> = named
        .filter(|act| act.object == moving.document)
        .map(|act| act.state.name())
        .collect();
    assert_eq!(named, ["document_erased"]);
    assert_eq!(store.copy().await.expect("copied"), 0);
}
