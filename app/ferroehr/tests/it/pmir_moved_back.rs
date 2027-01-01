// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restore of the clinical store alone brings a document back into the record it was moved
//! out of (#8908). The replay of the journal finds it, whoever opens the record and the
//! operator are told, and a person decides. No openEHR spec governs a restore or a move: our
//! own design.

use ferroehr::db::domain::DomainPools;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::service::admin::recovery::journal::JournalPlan;
use ferroehr::service::demographic::identity_feed::in_doubt::ToDo;
use ferroehr::service::demographic::identity_feed::in_doubt::decision::Decision;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::versioning::committer::with_committer;
use uuid::Uuid;

use crate::journal_replay::{begun, opened, replayed};
use crate::pmir_doubt::{ASKED, Two};
use crate::pmir_doubt_back::{copy_in, takes_back};
use crate::pmir_doubt_record::{refuses, takes_again};
use crate::pmir_doubt_sorted::{DECIDER, document, moves, object, own_record, told};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, reopened};
use crate::pmir_refusals::receive;
use crate::pmir_undone::review;
use crate::restored_erasures::{Moving, journalled, pool_of};
use crate::withdrawals::Place;

/// A record the index has answered, with a document of the first patient and one of the
/// second, whose record it is, over a clinical store that keeps a journal.
struct Answered {
    db: testkit::TestDb,
    place: Place,
    ehr: EhrId,
    /// The first patient's own record.
    first: EhrId,
    /// The document that is the first one's.
    theirs: Uuid,
    /// The other one.
    stays: Uuid,
}

impl Answered {
    async fn new(journal: bool) -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let place = Place::new();
        if journal {
            begun(&pool_of(&db, "clinical"), &place, "clinical").await;
        }
        let two = Two::as_one(&svc).await;
        let theirs = object(&document(&svc, two.ehr).await);
        let stays = object(&document(&svc, two.ehr).await);
        receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
        applied(&svc).await;
        receive(&svc, "answer", &two.the_seconds()).await;
        applied(&svc).await;
        let first = own_record(&svc, &two.of_first).await;
        assert!(!told(&svc, two.ehr).await, "the index has answered");
        if journal {
            journalled(&db, &place, "clinical").await;
        }
        Self {
            db,
            place,
            ehr: two.ehr,
            first,
            theirs,
            stays,
        }
    }

    /// A backup of now, and the server that goes on.
    async fn backup(&mut self) -> (testkit::TestDb, FerroEhrService) {
        let copy = self.db.backup().await.expect("a backup");
        (copy, reopened(&self.db).await)
    }

    async fn moves(&self, svc: &FerroEhrService) -> SortedRecord {
        moves(svc, self.ehr, &[self.theirs], Some(self.first))
            .await
            .expect("moved")
    }

    /// The clinical store of `copy` beside the party store that went on, after its replay.
    async fn replayed(&self, copy: &testkit::TestDb) -> (FerroEhrService, JournalPlan) {
        journalled(&self.db, &self.place, "clinical").await;
        let svc = alone(&self.db, copy);
        let stores = [opened(&pool_of(copy, "clinical"), &self.place, "clinical")];
        let plan = Box::pin(replayed(&svc, &stores)).await;
        (svc, plan)
    }

    /// The restored server of a backup from before the move.
    async fn restored(&mut self) -> (testkit::TestDb, FerroEhrService) {
        let (copy, lost) = self.backup().await;
        self.moves(&lost).await;
        let (svc, _) = self.replayed(&copy).await;
        assert!(told(&svc, self.ehr).await, "it is in doubt");
        (copy, svc)
    }
}

/// A server over the clinical store of `copy` alone, and the rest of `db`.
fn alone(db: &testkit::TestDb, copy: &testkit::TestDb) -> FerroEhrService {
    let mut pools = DomainPools::from_shared(&db.pool());
    pools.clinical = DomainPools::from_shared(&copy.pool()).clinical;
    FerroEhrService::new(&pools).with_ehr_index(EhrIndexProvider::Local)
}

/// The records a moved document stands in again, with those documents, as the operator sees
/// them.
async fn listed(svc: &FerroEhrService) -> Vec<(EhrId, Vec<Uuid>)> {
    let list = svc.pmir_refused().await.expect("the list");
    list.records_in_doubt
        .into_iter()
        .filter(|record| record.to_do == ToDo::StandsAgain)
        .map(|record| (record.ehr_id, record.documents))
        .collect()
}

/// What the plan says of each EHR that came back with a moved document.
fn back(plan: &JournalPlan) -> Vec<(Standing, Vec<Uuid>)> {
    let acts = plan.stores.iter().flat_map(|store| &store.acts);
    acts.filter(|line| !line.documents_back.is_empty())
        .map(|line| {
            assert!(line.to_do.is_some(), "it says what to do");
            (line.standing, line.documents_back.clone())
        })
        .collect()
}

async fn stands(db: &testkit::TestDb, document: Uuid) -> bool {
    sqlx::query_scalar("SELECT lifecycle_state <> '523' FROM clinical.vo_head WHERE vo_id = $1")
        .bind(document)
        .fetch_one(&db.pool())
        .await
        .expect("the document")
}

/// How often `ehr` is noted for the journal.
async fn notes(db: &testkit::TestDb, ehr: EhrId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM clinical.withdrawal_note WHERE object_id = $1")
        .bind(ehr)
        .fetch_one(&db.pool())
        .await
        .expect("the notes")
}

async fn dismisses(
    svc: &FerroEhrService,
    ehr: EhrId,
    objects: &[Uuid],
) -> Result<SortedRecord, ferroehr::error::ServiceError> {
    let why = (DECIDER, "it is this patient's after all");
    let work = svc.dismiss_documents_back(ehr, objects, why);
    Box::pin(with_committer(Some(operator()), work)).await
}

#[tokio::test]
async fn a_moved_document_back_in_an_answered_record_is_told() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    assert!(!told(&lost, one.ehr).await, "nothing is in doubt");

    let (svc, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(stands(&copy, one.theirs).await, "the replay moves nothing");
    assert!(told(&svc, one.ehr).await, "whoever opens it is told");
    assert!(
        !told(&svc, one.first).await,
        "the other record is as it was"
    );
    assert_eq!(listed(&svc).await, [(one.ehr, vec![one.theirs])]);
    let record = svc.record_in_doubt(one.ehr).await.expect("the record");
    assert_eq!(record.to_do, Some(ToDo::StandsAgain));
    for document in &record.documents {
        let again = document.object_id == one.theirs;
        assert_eq!(document.back_since.is_some(), again, "{document:?}");
    }
    let since = object(&document(&svc, one.ehr).await);
    assert_eq!(
        listed(&svc).await,
        [(one.ehr, vec![one.theirs])],
        "one written since, {since}, is the patient's"
    );
}

/// The page says what to check by hand then.
#[tokio::test]
async fn without_a_journal_nothing_tells_of_a_document_that_is_back() {
    let mut one = Answered::new(false).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    let svc = alone(&one.db, &copy);
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(stands(&copy, one.theirs).await, "it is back");
    assert!(!told(&svc, one.ehr).await);
    assert_eq!(listed(&svc).await, []);
}

#[tokio::test]
async fn a_move_that_was_taken_back_raises_nothing() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    takes_back(&lost, one.ehr, &[one.theirs])
        .await
        .expect("it comes back");
    let (svc, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), []);
    assert!(!told(&svc, one.ehr).await);
    assert_eq!(listed(&svc).await, []);
}

/// The backup has the document where it was for a while: a record no question is about.
#[tokio::test]
async fn a_lost_way_back_is_told_in_the_record_it_left() {
    let mut one = Answered::new(true).await;
    let (away, lost) = one.backup().await;
    drop(away);
    let mut record = one.moves(&lost).await;
    record
        .documents
        .retain(|document| document.object_id == one.theirs);
    let copied = copy_in(&record);
    drop(lost);
    let (copy, lost) = one.backup().await;
    takes_back(&lost, one.ehr, &[one.theirs])
        .await
        .expect("it comes back");
    let (svc, _) = one.replayed(&copy).await;
    assert!(told(&svc, one.first).await);
    assert_eq!(listed(&svc).await, [(one.first, vec![copied])]);
    let record = dismisses(&svc, one.first, &[copied]).await.expect("kept");
    assert_eq!(record.to_do, None);
    assert!(!told(&svc, one.first).await);
}

#[tokio::test]
async fn the_doubt_ends_when_the_document_is_moved_again() {
    let mut one = Answered::new(true).await;
    let (copy, svc) = one.restored().await;
    one.moves(&svc).await;
    assert!(!stands(&copy, one.theirs).await);
    assert!(!told(&svc, one.ehr).await);
    assert_eq!(listed(&svc).await, []);
}

#[tokio::test]
async fn the_doubt_ends_when_the_document_is_deleted() {
    let mut one = Answered::new(true).await;
    let (_copy, svc) = one.restored().await;
    let version = crate::pmir_doubt_sorted::latest(&svc, one.ehr, one.theirs).await;
    crate::pmir_undone::delete(&svc, one.ehr, &version, "of another patient").await;
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(!told(&svc, one.ehr).await);
    assert_eq!(listed(&svc).await, []);
}

#[tokio::test]
async fn the_doubt_ends_when_a_person_says_that_it_belongs_there() {
    let mut one = Answered::new(true).await;
    let (_copy, svc) = one.restored().await;
    dismisses(&svc, one.ehr, &[one.theirs, one.stays])
        .await
        .expect_err("the other one was never moved");
    assert!(told(&svc, one.ehr).await, "none is kept");
    let record = dismisses(&svc, one.ehr, &[one.theirs]).await.expect("kept");
    let [said, ..] = record.decisions.as_slice() else {
        panic!("a decision: {record:?}")
    };
    assert_eq!(
        (
            said.decision,
            said.decided_by.as_str(),
            said.reason.as_str()
        ),
        (Decision::Dismiss, DECIDER, "it is this patient's after all")
    );
    assert_eq!(record.to_do, None);
    assert!(!told(&svc, one.ehr).await);
    dismisses(&svc, one.ehr, &[one.theirs])
        .await
        .expect_err("it is said already");
}

#[tokio::test]
async fn an_erasure_takes_what_was_noted_along() {
    let mut one = Answered::new(true).await;
    let (copy, svc) = one.restored().await;
    svc.admin_ehr_delete(one.ehr).await.expect("erased");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.moved_document_back")
        .fetch_one(&copy.pool())
        .await
        .expect("the register");
    assert_eq!(left, 0);
    svc.settle_records_in_doubt().await.expect("settled");
    assert_eq!(listed(&svc).await, []);
}

/// The line is written from what is committed, so none says that a move which failed was made.
#[tokio::test]
async fn a_move_that_fails_after_its_note_leaves_no_line() {
    let mut one = Answered::new(true).await;
    let (copy, svc) = one.backup().await;
    let pool = one.db.pool();
    refuses(&pool, "clinical.version", "NEW.lifecycle_state = '523'").await;
    moves(&svc, one.ehr, &[one.theirs], Some(one.first))
        .await
        .expect_err("the deletion is refused");
    takes_again(&pool).await;
    assert_eq!(notes(&one.db, one.ehr).await, 0);
    svc.restrict_processing(one.ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("another act, which has a line");
    let (_restored, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), []);
}

#[tokio::test]
async fn a_journal_that_takes_no_line_refuses_the_move() {
    let one = Answered::new(true).await;
    let svc = reopened(&one.db).await;
    let store = opened(&pool_of(&one.db, "clinical"), &one.place, "clinical");
    store.set_refusing(true).await.expect("noted");
    moves(&svc, one.ehr, &[one.theirs], Some(one.first))
        .await
        .expect_err("nothing would say that it was moved");
    assert!(stands(&one.db, one.theirs).await);
    store.set_refusing(false).await.expect("noted");
    one.moves(&svc).await;
    assert!(!stands(&one.db, one.theirs).await);
}

/// The merge waits for a decision again, and the decision ends both.
#[tokio::test]
async fn a_document_of_an_undone_merge_waits_for_its_decision_again() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = crate::pmir_refusals::consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let lost = crate::pmir_refusals::consumer(&db, false).await;
    moving.ends(&lost).await;
    journalled(&db, &place, "clinical").await;

    let svc = alone(&db, &copy);
    let stores = [opened(&pool_of(&copy, "clinical"), &place, "clinical")];
    let plan = Box::pin(replayed(&svc, &stores)).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![moving.document])]);
    assert_eq!(
        listed(&svc).await,
        [(moving.both[1].ehr, vec![moving.document])]
    );
    svc.mark_undone_merges().await.expect("marked");
    let open = review(&svc).await;
    assert!(
        open.documents
            .iter()
            .any(|one| one.object_id == moving.document && !one.deleted),
        "{open:?}"
    );
    moving.ends(&svc).await;
    assert_eq!(listed(&svc).await, []);
}

/// Takes the clinical store of `db` back to the one a candidate left, which noted no move.
async fn of_the_candidate(db: &testkit::TestDb) {
    for statement in [
        "DROP FUNCTION clinical.document_moved() CASCADE",
        "DROP TABLE clinical.moved_document_back",
        "DELETE FROM clinical._sqlx_migrations WHERE version = 54",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("the store of the candidate");
    }
}

/// A move a candidate made before the journal had a line for it is noted once.
#[tokio::test]
async fn the_moves_of_a_candidate_are_noted_once() {
    let one = Answered::new(true).await;
    let svc = reopened(&one.db).await;
    one.moves(&svc).await;
    journalled(&one.db, &one.place, "clinical").await;
    assert_eq!(notes(&one.db, one.ehr).await, 0);
    of_the_candidate(&one.db).await;
    for start in ["the first", "the second"] {
        ferroehr::db::run_migrations(&one.db.pool())
            .await
            .expect("the migrations apply");
        assert_eq!(notes(&one.db, one.ehr).await, 1, "{start} start");
        assert_eq!(notes(&one.db, one.first).await, 0, "nothing left it");
    }
}

/// The upgrade notes the record again, so the replay cannot tell an act done since the
/// restore from that note: it leaves the withdrawal to a person and says so.
#[tokio::test]
async fn an_upgraded_backup_with_moves_leaves_the_act_by_hand_and_loses_nothing() {
    let mut one = Answered::new(true).await;
    let before = reopened(&one.db).await;
    one.moves(&before).await;
    journalled(&one.db, &one.place, "clinical").await;
    drop(before);
    let (copy, lost) = one.backup().await;
    moves(&lost, one.ehr, &[one.stays], Some(one.first))
        .await
        .expect("moved after the backup");
    lost.restrict_processing(one.ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("restricted after the backup");

    of_the_candidate(&copy).await;
    ferroehr::db::run_migrations(&copy.pool())
        .await
        .expect("the upgrade");
    let (svc, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), [(Standing::ByHand, vec![one.stays])]);
    assert!(stands(&copy, one.stays).await, "the replay moves nothing");
    assert!(!stands(&copy, one.theirs).await, "the first move holds");
    assert!(told(&svc, one.ehr).await, "whoever opens it is told");
    assert_eq!(listed(&svc).await, [(one.ehr, vec![one.stays])]);

    let stores = [opened(&pool_of(&copy, "clinical"), &one.place, "clinical")];
    let again = Box::pin(replayed(&svc, &stores)).await;
    let left: Vec<(Option<Uuid>, Standing)> = again
        .stores
        .iter()
        .flat_map(|store| &store.acts)
        .map(|line| (line.object_id, line.standing))
        .collect();
    assert_eq!(
        left,
        [(Some(one.ehr.0), Standing::ByHand)],
        "the act is owed until a person closes it"
    );
}
