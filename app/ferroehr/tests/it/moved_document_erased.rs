// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audits of a document that was moved to another record that is erased since
//! (#8693): which of them still name who a sender said it wrote for, on a store as
//! v6.0.0-rc20 wrote it too, and what the look for them reads of a large archive. No
//! openEHR spec governs a physical deletion: our own design (GDPR Art. 17).

use std::collections::BTreeSet;

use ferroehr::db::acquire::acquire;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use serde_json::{Value, json};
use sqlx::{Connection as _, PgPool};
use uuid::Uuid;

use crate::erasure_of_an_archive::{ARCHIVE, archive_of_others, buffers_of};
use crate::fixtures::{commit_audit, composition, lifecycle};
use crate::journal_replay::begun;
use crate::pmir_no_holder::{announced, known};
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{delete, document, merge, relocate, review, revise, undo, write};
use crate::restored_erasures::{Moving, journalled, left, pool_of, restored, told_of};
use crate::stated_commit_texts::in_schema;
use crate::withdrawals::Place;

/// A relative of the erased person, whom one sender stated.
const RELATIVE: &str = "Mother Of The Other";
/// Who sent documents of both patients.
const ENGINE: &str = "Ward Engine";
/// The committer of an audit whose content was erased.
const ERASED: &str = "erased";
/// Why a document of the erased person was withheld.
const THEIR_NOTE: &str = "tell her the biopsy result first";
/// Why a document of the other patient was withheld.
const OWN_NOTE: &str = "explain the scan first";

/// Commits one CONTRIBUTION of `names` to `ehr`, all of it stated by `committer`; its
/// documents.
pub(crate) async fn sent(
    svc: &FerroEhrService,
    pool: &PgPool,
    ehr: EhrId,
    committer: &str,
    names: &[&str],
) -> Vec<Uuid> {
    let versions: Vec<Value> = names
        .iter()
        .map(|name| {
            json!({
                "lifecycle_state": lifecycle("532"),
                "commit_audit": commit_audit("249", "creation", committer),
                "data": composition(name)
            })
        })
        .collect();
    let mut audit = commit_audit("249", "creation", committer);
    audit["description"] =
        json!({ "_type": "DV_TEXT", "value": format!("Received from {committer}") });
    let body = json!({ "audit": audit, "versions": versions });
    Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .expect("the CONTRIBUTION commits");
    sqlx::query_scalar(
        "SELECT vo_id FROM clinical.version WHERE contribution_id = \
           (SELECT max(id::text)::uuid FROM clinical.contribution WHERE ehr_id = $1)",
    )
    .bind(ehr.0)
    .fetch_all(pool)
    .await
    .expect("its documents")
}

/// Stores each stated committer as v6.0.0-rc20 did: in the part that audits share, with
/// none on the audit's own row.
async fn as_rc20_stored_them(pool: &PgPool) {
    in_schema(
        pool,
        "clinical",
        "WITH a AS (SELECT f.id, p.system_id, p.description, f.committer \
              FROM commit_audit_facts f JOIN commit_audit_shared p ON p.id = f.shared \
              WHERE f.committer ->> '_type' = 'PARTY_IDENTIFIED'), \
         s AS (INSERT INTO commit_audit_shared (digest, system_id, description, committer) \
              SELECT sha256(convert_to(format( \
                         '{\"committer\":%s,\"description\":%s,\"system_id\":%s}', \
                         d.committer, coalesce(d.description::text, 'null'), \
                         to_json(d.system_id)), 'UTF8')), \
                     d.system_id, d.description, d.committer \
              FROM (SELECT DISTINCT system_id, description, committer FROM a) d \
              RETURNING id, system_id, description, committer) \
         UPDATE commit_audit_facts f SET committer = NULL, shared = s.id \
           FROM a JOIN s ON s.committer = a.committer AND s.system_id = a.system_id \
                AND s.description IS NOT DISTINCT FROM a.description \
          WHERE f.id = a.id",
    )
    .await;
}

/// The committers a read answers for the versions of `document` and their CONTRIBUTIONs.
async fn committers(pool: &PgPool, document: Uuid) -> BTreeSet<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT a.committer ->> 'name' FROM clinical.version v \
           JOIN clinical.contribution c ON c.id = v.contribution_id \
           JOIN clinical.commit_audit a ON a.id IN (v.commit_audit_id, c.commit_audit_id) \
          WHERE v.vo_id = $1",
    )
    .bind(document)
    .fetch_all(pool)
    .await
    .expect("the audits read")
    .into_iter()
    .collect()
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The committers the query of the book finds: `operations-admin-apis.md`, "A committer
/// that a sender stated".
async fn unused(pool: &PgPool) -> BTreeSet<String> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT s.committer ->> 'name' FROM clinical.commit_audit_shared s \
         WHERE NOT EXISTS (SELECT FROM clinical.commit_audit_facts f WHERE f.shared = s.id)",
    )
    .fetch_all(pool)
    .await
    .expect("the shared parts read")
    .into_iter()
    .flatten()
    .collect()
}

/// Notes on `document` why it was held back from the person and why it was restricted
/// once: `access_delay` and `restriction` keep a row for each document.
async fn withheld(pool: &PgPool, document: Uuid, note: &str) {
    for sql in [
        "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until, note) \
         SELECT ehr_id, vo_id, 'professional', now() + interval '1 day', $2 \
         FROM clinical.vo_head WHERE vo_id = $1",
        "INSERT INTO clinical.restriction (ehr_id, vo_id, ground, lifted_at, note) \
         SELECT ehr_id, vo_id, 'gdpr-18-1-a', now(), $2 \
         FROM clinical.vo_head WHERE vo_id = $1",
    ] {
        let written = sqlx::query(sql)
            .bind(document)
            .bind(note)
            .execute(pool)
            .await;
        assert_eq!(written.expect(sql).rows_affected(), 1, "{sql}");
    }
}

/// Who erased the EHR the documents were moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Erased {
    /// This release.
    Now,
    /// v6.0.0-rc20, which settled the move, and this release migrates the store.
    ByRc20,
    /// An earlier candidate, which left the move naming the erased EHR.
    ByRc19,
    /// The same beside this release, after which the operator runs what the book says.
    BesideRc19,
}

/// What empties the documents an earlier candidate left: the migration, also while the
/// journal of withdrawals cannot be written, or what the book has the operator run.
fn repair(how: Erased) -> &'static str {
    if how == Erased::BesideRc19 {
        let book = include_str!("../../../../website/book/src/upgrades.md");
        let from = book
            .find("UPDATE clinical.undone_merge_decision")
            .expect("the statement stands in the book");
        let end = book[from..].find(';').expect("it ends");
        return &book[from..from + end];
    }
    concat!(
        "UPDATE withdrawal_head SET kept = true, refusing = true;",
        include_str!("../../migrations/clinical/0044_moved_document_erased.sql")
    )
}

/// Two senders wrote for a patient while two were merged, one of them for the other one
/// too, on a store of v6.0.0-rc20. The documents are moved, the patient is erased.
async fn erased_after_rc20(how: Erased) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let mut theirs = sent(&svc, &pool, b.ehr, RELATIVE, &["From Home"]).await;
    theirs.extend(sent(&svc, &pool, b.ehr, ENGINE, &["From The Ward"]).await);
    let own = sent(&svc, &pool, b.ehr, ENGINE, &["Of This Patient"]).await;
    withheld(&pool, own[0], OWN_NOTE).await;
    as_rc20_stored_them(&pool).await;
    undo(&svc, &both).await;
    let open = review(&svc).await;
    relocate(&svc, &open, &theirs, false).await.expect("moved");
    // Held since: a move refuses a document that a professional holds back.
    withheld(&pool, theirs[0], THEIR_NOTE).await;
    if how == Erased::BesideRc19 {
        in_schema(
            &pool,
            "clinical",
            "ALTER TABLE undone_merge_decision DISABLE TRIGGER moved_document_erased",
        )
        .await;
    } else if how != Erased::Now {
        in_schema(
            &pool,
            "clinical",
            "DROP FUNCTION moved_document_erased() CASCADE; \
             DROP INDEX ix_undone_merge_decision_to_ehr",
        )
        .await;
    }
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    if matches!(how, Erased::ByRc19 | Erased::BesideRc19) {
        sqlx::query(
            "UPDATE clinical.undone_merge_decision \
             SET decision = 'move', to_ehr_id = $1, moved_to = moved_from \
             WHERE moved_from IS NOT NULL",
        )
        .bind(a.ehr.0)
        .execute(&pool)
        .await
        .expect("the moves as they were left");
    }
    if how == Erased::BesideRc19 {
        in_schema(
            &pool,
            "clinical",
            "ALTER TABLE undone_merge_decision ENABLE TRIGGER moved_document_erased",
        )
        .await;
    }
    if how != Erased::Now {
        let left = committers(&pool, theirs[0]).await;
        assert!(left.contains(RELATIVE), "{how:?}: before it, {left:?}");
        in_schema(&pool, "clinical", repair(how)).await;
    }

    for document in &theirs {
        assert_eq!(
            committers(&pool, *document).await,
            names(&[ERASED]),
            "{how:?}: a document of the erased patient"
        );
    }
    assert_eq!(
        committers(&pool, own[0]).await,
        names(&[ENGINE]),
        "{how:?}: this patient's own document"
    );
    let noted = crate::erasure_reach::naming(&pool, "clinical", &[THEIR_NOTE.to_owned()]).await;
    assert!(noted.is_empty(), "{how:?}: the note is left in {noted:?}");
    assert_eq!(
        crate::erasure_reach::naming(&pool, "clinical", &[OWN_NOTE.to_owned()]).await,
        names(&["access_delay", "restriction"]),
        "{how:?}: the notes on this patient's own document"
    );
    let unused = unused(&pool).await;
    assert!(unused.contains(RELATIVE), "{how:?}: found in {unused:?}");
    assert!(!unused.contains(ENGINE), "{how:?}: in use, {unused:?}");
}

#[tokio::test]
async fn a_committer_rc20_shared_is_not_read_after_the_erasure() {
    Box::pin(erased_after_rc20(Erased::Now)).await;
}

#[tokio::test]
async fn a_committer_rc20_shared_is_not_read_after_the_upgrade() {
    Box::pin(erased_after_rc20(Erased::ByRc20)).await;
    Box::pin(erased_after_rc20(Erased::ByRc19)).await;
}

#[tokio::test]
async fn an_erasure_beside_rc19_is_completed_by_the_statement_of_the_book() {
    Box::pin(erased_after_rc20(Erased::BesideRc19)).await;
}

/// RM common master06 §Contributions: one CONTRIBUTION has one audit for all it brings,
/// so that audit goes once nothing it brought stands, and stays while something does.
#[tokio::test]
async fn documents_that_came_together_keep_no_audit_for_each_other() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let together = sent(&svc, &pool, b.ehr, RELATIVE, &["One", "Two"]).await;
    let mixed = sent(&svc, &pool, b.ehr, ENGINE, &["Theirs", "Of This Patient"]).await;
    let [theirs, own] = mixed.as_slice() else {
        panic!("two documents: {mixed:?}");
    };
    undo(&svc, &both).await;
    let open = review(&svc).await;
    let moved = [together.as_slice(), &[*theirs]].concat();
    relocate(&svc, &open, &moved, false).await.expect("moved");
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    let left = crate::erasure_reach::naming(&pool, "clinical", &[RELATIVE.to_owned()]).await;
    assert!(left.is_empty(), "who stated both is left in {left:?}");
    for document in &together {
        assert_eq!(committers(&pool, *document).await, names(&[ERASED]));
    }
    assert_eq!(
        committers(&pool, *theirs).await,
        names(&[ERASED, ENGINE]),
        "the CONTRIBUTION brought this patient's document too"
    );
    assert_eq!(committers(&pool, *own).await, names(&[ENGINE]));
}

/// The look for what else a CONTRIBUTION brought goes by the documents of its EHR.
#[tokio::test]
async fn an_erasure_reads_no_archive_of_others() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    let mut theirs = sent(&svc, &pool, both[1].ehr, RELATIVE, &["One"]).await;
    theirs.extend(sent(&svc, &pool, both[1].ehr, RELATIVE, &["Two"]).await);
    undo(&svc, &both).await;
    let open = review(&svc).await;
    relocate(&svc, &open, &theirs, false).await.expect("moved");
    svc.archive_ehrs(&[both[1].ehr]).await.expect("archived");
    archive_of_others(&pool, 40_000).await;

    let mut conn = acquire(&pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    let (before, pages) = buffers_of(&mut tx, ARCHIVE).await;
    sqlx::query(
        "UPDATE clinical.undone_merge_decision \
         SET decision = 'leave', to_ehr_id = NULL, moved_to = NULL",
    )
    .execute(&mut *tx)
    .await
    .expect("the moves are settled");
    let read = buffers_of(&mut tx, ARCHIVE).await.0 - before;
    tx.commit().await.expect("the commit");
    assert_eq!(
        committers(&pool, theirs[0]).await,
        names(&[ERASED]),
        "both documents are emptied"
    );
    assert!(read > 0, "the versions of this record lie there");
    assert!(
        read * 4 < pages,
        "{read} buffers read of an archive of {pages} pages"
    );
}

/// The uid of the newest version of `document`.
async fn newest(db: &testkit::TestDb, document: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version::text \
           FROM clinical.version WHERE vo_id = $1 ORDER BY sys_version DESC LIMIT 1",
    )
    .bind(document)
    .fetch_one(&db.pool())
    .await
    .expect("its newest version")
}

/// Brings the deleted `document` of `ehr` back (RM common master06 §Version Lifecycle, the
/// `revert` edge).
async fn brought_back(db: &testkit::TestDb, svc: &FerroEhrService, ehr: EhrId, document: Uuid) {
    let restoring = json!({
        "audit": commit_audit("251", "modification", ENGINE),
        "versions": [{
            "commit_audit": commit_audit("816", "restoration", ENGINE),
            "lifecycle_state": lifecycle("532"),
            "preceding_version_uid": { "value": newest(db, document).await },
            "data": composition("Brought Back")
        }]
    });
    Box::pin(svc.create_ehr_contribution(ehr, restoring))
        .await
        .expect("it is brought back");
}

/// A document that was written, deleted and brought back while the two were merged, which is
/// undone: every version is of the merge, so a move takes it whole.
async fn revived(db: &testkit::TestDb, svc: &FerroEhrService) -> Moving {
    let both = announced(svc).await;
    merge(svc, &both).await;
    let written = write(svc, both[1].ehr, "Theirs").await;
    let document = document(&written);
    delete(svc, both[1].ehr, &written, "By mistake").await;
    brought_back(db, svc, both[1].ehr, document).await;
    undo(svc, &both).await;
    Moving { both, document }
}

/// A document that was deleted and brought back before its move, which stopped after the
/// copy, stands until the erasure. So a version written after the stop goes too, and the
/// change feed is told.
#[tokio::test]
async fn a_move_that_stopped_of_a_document_brought_back_before_it_leaves_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = revived(&db, &svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.stops(&db, &svc).await;
    let begun: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.undone_merge_decision \
          WHERE vo_id = $1 AND decision = 'move'",
    )
    .bind(moved)
    .fetch_one(&db.pool())
    .await
    .expect("the decisions");
    assert_eq!(begun, 1, "the move began");
    revise(&svc, b.ehr, &newest(&db, moved).await).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(left(&db, &[moved]).await, (0, 0));
    assert_eq!(told_of(&db, moved).await.len(), 1, "the feed is told");
}

/// A document that is brought back after its move ended is of the record it stands in, so an
/// erasure of the other one leaves that version, and the change feed hears of none.
#[tokio::test]
async fn a_document_brought_back_after_its_move_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.ends(&svc).await;
    brought_back(&db, &svc, b.ehr, moved).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    let (content, stands) = left(&db, &[moved]).await;
    assert!(content > 0 && stands == 1, "{content} rows, {stands}");
    assert_eq!(told_of(&db, moved).await.len(), 0, "no tombstone");
}

/// The backup is from before the move, with a deletion that was taken back in it: the replay
/// empties the document and tells the change feed.
#[tokio::test]
async fn a_replay_tells_of_a_document_that_was_brought_back_before_the_backup() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    let svc = consumer(&db, true).await;
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let moving = revived(&db, &svc).await;
    let ([a, _], moved) = (&moving.both, moving.document);
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = consumer(&db, false).await;
    moving.ends(&svc).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    restored(&copy, &place, "clinical").await;
    assert_eq!(left(&copy, &[moved]).await, (0, 0));
    assert_eq!(told_of(&copy, moved).await.len(), 1, "the feed is told");
}

/// Which versions of `document` have content, in their order.
async fn with_content(db: &testkit::TestDb, document: Uuid) -> Vec<bool> {
    sqlx::query_scalar(
        "SELECT body IS NOT NULL FROM clinical.version WHERE vo_id = $1 ORDER BY sys_version",
    )
    .bind(document)
    .fetch_all(&db.pool())
    .await
    .expect("its versions")
}

/// Begins a move of the newest version of `document` from `ehr` to a third person, which
/// stops before its copy.
async fn goes_to_a_third(db: &testkit::TestDb, svc: &FerroEhrService, ehr: EhrId, document: Uuid) {
    let third = known(svc, "C", "NAT-C").await;
    sqlx::query(
        "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                reason, decided_by, to_ehr_id, moved_from) \
         VALUES ($1, $2, $3, 'move', 'theirs', 'operator', $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(ehr.0)
    .bind(document)
    .bind(third.ehr.0)
    .bind(newest(db, document).await)
    .execute(&db.pool())
    .await
    .expect("the second move begins");
}

/// The document was moved and brought back, and a move of what was brought back to a third
/// person stopped. The erasure of the record the first move went to leaves that version.
#[tokio::test]
async fn an_erasure_leaves_the_version_another_move_is_to_bring() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.ends(&svc).await;
    brought_back(&db, &svc, b.ehr, moved).await;
    goes_to_a_third(&db, &svc, b.ehr, moved).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(with_content(&db, moved).await, [false, false, true]);
    assert_eq!(told_of(&db, moved).await.len(), 0, "no tombstone");
}

/// The same where the first move stopped as well and nobody deleted the document.
#[tokio::test]
async fn an_erasure_beside_two_moves_that_stopped_takes_its_own_version() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.stops(&db, &svc).await;
    revise(&svc, b.ehr, &newest(&db, moved).await).await;
    goes_to_a_third(&db, &svc, b.ehr, moved).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(with_content(&db, moved).await, [false, true]);
    assert_eq!(told_of(&db, moved).await.len(), 1, "the feed is told");
}

/// The move stopped after its copy, and then a person deleted the document where it was and
/// brought it back. The version the move was of goes and the feed is told; the one that was
/// brought back is of the record it stands in.
#[tokio::test]
async fn a_document_a_person_brought_back_after_its_move_stopped_is_told() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.stops(&db, &svc).await;
    delete(&svc, b.ehr, &newest(&db, moved).await, "By mistake").await;
    brought_back(&db, &svc, b.ehr, moved).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(with_content(&db, moved).await, [false, false, true]);
    assert_eq!(told_of(&db, moved).await.len(), 1, "the feed is told");
}

/// The move stopped between its own deletion and its mark: the audit of the deletion says
/// whose it is, so this is a move that ended.
#[tokio::test]
async fn a_move_that_stopped_after_its_own_deletion_is_told_as_one_that_ended() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let moving = Moving::undone(&svc).await;
    let ([a, b], moved) = (&moving.both, moving.document);
    moving.ends(&svc).await;
    sqlx::query("UPDATE clinical.undone_merge_decision SET done_at = NULL WHERE vo_id = $1")
        .bind(moved)
        .execute(&db.pool())
        .await
        .expect("the mark is taken back");
    brought_back(&db, &svc, b.ehr, moved).await;
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    assert_eq!(with_content(&db, moved).await, [false, false, true]);
    assert_eq!(told_of(&db, moved).await.len(), 0, "no tombstone");
}
