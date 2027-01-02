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
use ferroehr::service::demographic::identity_feed::in_doubt::decision::Decision;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::service::demographic::identity_feed::in_doubt::{DocumentBack, ToDo, Went};
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::versioning::committer::with_committer;
use ferroehr::withdrawals::access::{EhrAccess, MovedOut, State};
use serde_json::json;
use uuid::Uuid;

use crate::fixtures::{commit_audit, lifecycle};
use crate::journal_replay::{begun, opened, replayed};
use crate::pmir_doubt::{ASKED, Two};
use crate::pmir_doubt_back::{copy_in, takes_back};
use crate::pmir_doubt_record::{refuses, takes_again};
use crate::pmir_doubt_sorted::{DECIDER, document, moves, object, own_record, told};
use crate::pmir_no_holder::{applied, known};
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, reopened};
use crate::pmir_refusals::receive;
use crate::pmir_undone::review;
use crate::restored_erasures::{Moving, journalled, left, moved_on, pool_of};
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
        Self::made(journal, true).await
    }

    /// The same before the index answers.
    async fn asked() -> Self {
        Self::made(true, false).await
    }

    async fn made(journal: bool, answered: bool) -> Self {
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
        if answered {
            receive(&svc, "answer", &two.the_seconds()).await;
            applied(&svc).await;
        }
        let first = own_record(&svc, &two.of_first).await;
        assert_eq!(
            told(&svc, two.ehr).await,
            !answered,
            "until the index has answered"
        );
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
        self.replayed_on(copy).await
    }

    /// The same, when the newest lines are of a store that was restored before.
    async fn replayed_on(&self, copy: &testkit::TestDb) -> (FerroEhrService, JournalPlan) {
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
    let shown = svc.pmir_refused().await.expect("the list");
    shown
        .records_in_doubt
        .into_iter()
        .filter(|record| record.to_do == ToDo::StandsAgain)
        .map(|record| {
            let documents = record.documents.iter().map(|one| one.object_id);
            (record.ehr_id, documents.collect())
        })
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

/// What a line of the record of `one` says now.
async fn accessed(db: &testkit::TestDb, one: &Answered) -> EhrAccess {
    let store = opened(&pool_of(db, "clinical"), &one.place, "clinical");
    match store.now(one.ehr.0).await.expect("it reads") {
        State::Ehr(access) => access,
        other => panic!("the record is there: {other:?}"),
    }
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
    let work = svc.keep_documents_back(ehr, objects, why);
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
        (Decision::Keep, DECIDER, "it is this patient's after all")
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

/// The restored server of a backup a candidate left with a move in it, after an upgrade and
/// the replay. Another move and a restriction came after the backup.
async fn upgraded() -> (Answered, testkit::TestDb, FerroEhrService, JournalPlan) {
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
    (one, copy, svc, plan)
}

/// The upgrade notes the record again, so the replay cannot tell an act done since the
/// restore from that note: it leaves the withdrawal to a person and says so.
#[tokio::test]
async fn an_upgraded_backup_with_moves_leaves_the_act_by_hand_and_loses_nothing() {
    let (one, copy, svc, plan) = Box::pin(upgraded()).await;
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

/// The first replay puts an objection in force, so a line written on the restored store is
/// the newest of the record when the same backup is restored again.
#[tokio::test]
async fn the_same_backup_restored_again_is_told_again() {
    let mut one = Answered::new(true).await;
    let (first, kept) = one.backup().await;
    drop(kept);
    let (second, lost) = one.backup().await;
    one.moves(&lost).await;
    lost.set_research_objection(one.ehr, true, None)
        .await
        .expect("the patient objects after the backup");
    let (_svc, plan) = one.replayed(&first).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(accessed(&first, &one).await.objects, "the act is done");

    let (svc, plan) = one.replayed_on(&second).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(told(&svc, one.ehr).await, "whoever opens it is told again");
}

/// What a person said is of the document as it stood then, and a move came after it.
#[tokio::test]
async fn a_dismissal_in_the_backup_hides_no_later_move() {
    let mut one = Answered::new(true).await;
    let (mut copy, svc) = one.restored().await;
    dismisses(&svc, one.ehr, &[one.theirs]).await.expect("kept");
    drop(svc);
    journalled(&copy, &one.place, "clinical").await;
    let later = copy.backup().await.expect("a backup");
    let svc = alone(&one.db, &copy);
    one.moves(&svc).await;
    journalled(&copy, &one.place, "clinical").await;
    drop(svc);

    let (svc, plan) = one.replayed_on(&later).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(told(&svc, one.ehr).await, "whoever opens it is told");
    assert_eq!(listed(&svc).await, [(one.ehr, vec![one.theirs])]);
}

/// The line that told of it is read again while its act is owed, and says nothing new.
#[tokio::test]
async fn what_was_said_stands_when_an_owed_act_is_replayed_again() {
    let (one, copy, svc, plan) = Box::pin(upgraded()).await;
    assert_eq!(back(&plan), [(Standing::ByHand, vec![one.stays])]);
    dismisses(&svc, one.ehr, &[one.stays]).await.expect("kept");
    let (svc, again) = one.replayed_on(&copy).await;
    assert_eq!(back(&again), []);
    assert!(!told(&svc, one.ehr).await, "it was said to belong there");
}

/// The records in doubt as the operator is shown them.
async fn list_of(svc: &FerroEhrService) -> serde_json::Value {
    let shown = svc.pmir_refused().await.expect("the list");
    serde_json::to_value(shown.records_in_doubt).expect("it serializes")
}

#[tokio::test]
async fn a_plan_applied_twice_notes_a_document_once() {
    let mut one = Answered::new(true).await;
    let (copy, svc) = one.restored().await;
    let before = list_of(&svc).await;
    let (svc, again) = one.replayed_on(&copy).await;
    assert_eq!(back(&again), []);
    assert_eq!(list_of(&svc).await, before);
}

/// The operator sees where it had gone, as nothing else in the restored store says it.
#[tokio::test]
async fn the_operator_sees_where_the_document_had_gone() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    let mut moved = one.moves(&lost).await;
    moved
        .documents
        .retain(|document| document.object_id == one.theirs);
    let decided = moved.documents.remove(0).decided.expect("a move");
    let became = decided.moved_to.expect("the copy");
    let (svc, _) = one.replayed(&copy).await;

    let went = Some(Went {
        went_to: one.first,
        became,
    });
    let shown = svc.pmir_refused().await.expect("the list");
    let [record] = shown.records_in_doubt.as_slice() else {
        panic!("one record: {shown:?}")
    };
    assert_eq!(
        record.documents,
        [DocumentBack {
            object_id: one.theirs,
            went: went.clone(),
        }]
    );
    let record = svc.record_in_doubt(one.ehr).await.expect("the record");
    for document in &record.documents {
        let expected = went.clone().filter(|_| document.object_id == one.theirs);
        assert_eq!(document.went, expected, "{document:?}");
    }
}

/// Nothing ties the two any more then, neither in the store nor in the line.
#[tokio::test]
async fn the_erasure_of_the_other_patient_takes_where_it_had_gone_along() {
    let mut one = Answered::new(true).await;
    let (copy, svc) = one.restored().await;
    journalled(&copy, &one.place, "clinical").await;
    svc.admin_ehr_delete(one.first).await.expect("erased");
    assert_eq!(notes(&copy, one.ehr).await, 1, "its line is written anew");
    let nameless = MovedOut {
        document: one.theirs,
        to: None,
        became: None,
    };
    assert_eq!(accessed(&copy, &one).await.moved, [nameless]);
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(told(&svc, one.ehr).await, "the document still waits");
    let shown = svc.pmir_refused().await.expect("the list");
    let went: Vec<_> = shown
        .records_in_doubt
        .iter()
        .flat_map(|record| &record.documents)
        .map(|document| (document.object_id, document.went.clone()))
        .collect();
    assert_eq!(went, [(one.theirs, None)]);
}

/// The document was erased with the record it had gone to, and no line names it as moved.
#[tokio::test]
async fn a_patient_erased_after_the_move_leaves_no_doubt() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    journalled(&one.db, &one.place, "clinical").await;
    assert_eq!(accessed(&one.db, &one).await.moved.len(), 1);
    lost.admin_ehr_delete(one.first).await.expect("erased");
    assert_eq!(notes(&one.db, one.ehr).await, 1, "its line is written anew");
    assert_eq!(accessed(&one.db, &one).await.moved, []);
    let (svc, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), []);
    assert_eq!(left(&copy, &[one.theirs]).await, (0, 0), "it is erased");
    assert!(!told(&svc, one.ehr).await);
    assert_eq!(listed(&svc).await, []);
}

#[tokio::test]
async fn a_deletion_ends_the_notice_at_once() {
    let mut one = Answered::new(true).await;
    let (_copy, svc) = one.restored().await;
    let version = crate::pmir_doubt_sorted::latest(&svc, one.ehr, one.theirs).await;
    crate::pmir_undone::delete(&svc, one.ehr, &version, "of another patient").await;
    assert!(!told(&svc, one.ehr).await, "before the next look");
}

/// A CONTRIBUTION deletes the document: the notice ends with it as well.
#[tokio::test]
async fn a_deletion_in_a_contribution_ends_the_notice_at_once() {
    let mut one = Answered::new(true).await;
    let (_copy, svc) = one.restored().await;
    let version = crate::pmir_doubt_sorted::latest(&svc, one.ehr, one.theirs).await;
    let deleted = json!({
        "versions": [{
            "preceding_version_uid": { "value": version },
            "lifecycle_state": lifecycle("523"),
            "commit_audit": commit_audit("523", "deleted", "author"),
        }],
        "audit": commit_audit("523", "deleted", "author")
    });
    svc.ehr_contribution_commit(one.ehr, deleted, false, &Unscoped)
        .await
        .expect("the CONTRIBUTION commits");
    assert!(!told(&svc, one.ehr).await, "before the next look");
}

/// The index had not answered: one record waits for two things.
#[tokio::test]
async fn a_record_with_an_open_question_is_listed_once() {
    let mut one = Answered::asked().await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    let (svc, _) = one.replayed(&copy).await;
    let shown = svc.pmir_refused().await.expect("the list");
    let [record] = shown.records_in_doubt.as_slice() else {
        panic!("one record: {shown:?}")
    };
    assert_eq!((record.ehr_id, record.to_do), (one.ehr, ToDo::Open));
    let documents: Vec<Uuid> = record.documents.iter().map(|one| one.object_id).collect();
    assert_eq!(documents, [one.theirs]);
}

#[tokio::test]
async fn a_document_moved_back_and_moved_again_is_told() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    let record = takes_back(&lost, one.ehr, &[one.theirs])
        .await
        .expect("it comes back");
    let again: Vec<Uuid> = record
        .documents
        .iter()
        .filter(|document| !document.deleted && document.object_id != one.stays)
        .map(|document| document.object_id)
        .collect();
    moves(&lost, one.ehr, &again, Some(one.first))
        .await
        .expect("moved again");
    let (svc, plan) = one.replayed(&copy).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(told(&svc, one.ehr).await);
}

/// From one record to a second and on to a third, with a backup from before each move.
#[tokio::test]
async fn a_document_moved_twice_is_told_where_the_backup_has_it() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = crate::pmir_refusals::consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    let third = known(&svc, "C", "NAT-C").await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let before = db.backup().await.expect("a backup");
    let lost = crate::pmir_refusals::consumer(&db, false).await;
    moving.ends(&lost).await;
    journalled(&db, &place, "clinical").await;
    drop(lost);
    let between = db.backup().await.expect("a backup");
    let lost = crate::pmir_refusals::consumer(&db, false).await;
    let [second, first] = [moving.both[0].ehr, moving.both[1].ehr];
    let [middle, _] = moved_on(&db, &lost, second, third.ehr).await;
    journalled(&db, &place, "clinical").await;

    for (copy, record, document) in [
        (&before, first, moving.document),
        (&between, second, middle),
    ] {
        let svc = alone(&db, copy);
        let stores = [opened(&pool_of(copy, "clinical"), &place, "clinical")];
        let plan = Box::pin(replayed(&svc, &stores)).await;
        assert_eq!(back(&plan), [(Standing::Done, vec![document])]);
        assert!(told(&svc, record).await);
        assert_eq!(listed(&svc).await, [(record, vec![document])]);
        let shown = svc.pmir_refused().await.expect("the list");
        let went: Vec<Option<EhrId>> = shown
            .records_in_doubt
            .iter()
            .flat_map(|record| &record.documents)
            .map(|document| document.went.as_ref().map(|went| went.went_to))
            .collect();
        assert_eq!(went, [Some(third.ehr)], "where it is at the end");
    }
}

/// The backup has the decision, so the merge it is of asks for the document.
#[tokio::test]
async fn a_move_the_backup_has_half_done_is_left_to_its_merge() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = crate::pmir_refusals::consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = Moving::undone(&svc).await;
    moving.stops(&db, &svc).await;
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let lost = crate::pmir_refusals::consumer(&db, false).await;
    moving.ends(&lost).await;
    journalled(&db, &place, "clinical").await;

    let svc = alone(&db, &copy);
    let stores = [opened(&pool_of(&copy, "clinical"), &place, "clinical")];
    let plan = Box::pin(replayed(&svc, &stores)).await;
    assert_eq!(back(&plan), []);
    svc.mark_undone_merges().await.expect("marked");
    assert!(stands(&copy, moving.document).await);
    moving.ends(&svc).await;
    assert!(!stands(&copy, moving.document).await, "the move goes on");
}

#[tokio::test]
async fn both_stores_restored_to_different_moments_are_told() {
    let mut one = Answered::new(true).await;
    let (copy, lost) = one.backup().await;
    one.moves(&lost).await;
    drop(lost);
    let (party, _gone) = one.backup().await;
    journalled(&one.db, &one.place, "clinical").await;
    let svc = alone(&party, &copy);
    let stores = [opened(&pool_of(&copy, "clinical"), &one.place, "clinical")];
    let plan = Box::pin(replayed(&svc, &stores)).await;
    assert_eq!(back(&plan), [(Standing::Done, vec![one.theirs])]);
    assert!(told(&svc, one.ehr).await);
}
