// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document whose content was erased with the EHR it had been moved to stays erased: an
//! import, a load and a replay ask for it by its id (#8829, GDPR Art. 17). No openEHR spec
//! governs a restore, a load or a physical deletion: our own design.

use std::collections::BTreeSet;

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Clash;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::Standing;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use openehr_rm::prelude::Extract;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::{create_ehr, seed_extract_ehr};
use crate::journal_replay::{begun, journal, opened};
use crate::operator_acts::{drained, recording};
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{document, write};
use crate::restored_erasures::{Moving, journalled, left, plain, pool_of, restored};
use crate::whole_repository::WholeRepository as _;
use crate::withdrawals::Place;

fn received(extract: &Value) -> Extract {
    openehr_its::json::from_canonical_value(extract).expect("an extract")
}

/// The kind and the message of the `409` that `imported` is.
fn refusal<T: std::fmt::Debug>(imported: Result<T, ServiceError>) -> (Clash, String) {
    match imported {
        Err(ServiceError::Conflict(clash)) => (clash.kind, clash.message.clone()),
        other => panic!("no conflict: {other:?}"),
    }
}

async fn create_under(svc: &FerroEhrService, ehr: EhrId) {
    Box::pin(svc.create_ehr_with_id_meta(ehr, WriteRequest::new(None)))
        .await
        .expect("a new id is free");
}

/// When `document` was erased, as the register says.
async fn registered(pool: &PgPool, document: Uuid) -> Option<jiff::Timestamp> {
    let at: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT deleted_at FROM clinical.document_deletion WHERE vo_id = $1")
            .bind(document)
            .fetch_optional(pool)
            .await
            .expect("the register reads");
    at.map(jiff_sqlx::Timestamp::to_jiff)
}

/// A document that was written, moved and erased after the backup, with what was made of
/// its first record before the move.
struct Since {
    db: testkit::TestDb,
    copy: testkit::TestDb,
    place: Place,
    svc: FerroEhrService,
    moving: Moving,
    /// A record of the dump that nothing was erased of.
    beside: EhrId,
    extract: Value,
    dump: String,
}

impl Since {
    /// The document is moved, and neither record is erased yet.
    async fn moved() -> Self {
        let mut db = testkit::db().await.expect("testkit database");
        let place = Place::new();
        let svc = consumer(&db, true).await;
        begun(&pool_of(&db, "clinical"), &place, "clinical").await;
        journalled(&db, &place, "clinical").await;
        drop(svc);
        let copy = db.backup().await.expect("a backup");
        let svc = consumer(&db, false).await;
        let moving = Moving::undone(&svc).await;
        let first = moving.both[1].ehr;
        let extract = svc.export_ehr(first, &Unscoped).await.expect("exported");
        let beside = create_ehr(&svc).await;
        let dump = archive_dir();
        let dumped = svc.export_ehrs(dump.clone(), ExportSpec::canonical_json(1));
        dumped.await.expect("dumped");
        assert!(left(&db, &[moving.document]).await.0 > 0, "it has content");
        moving.ends(&svc).await;
        Self {
            db,
            copy,
            place,
            svc,
            moving,
            beside,
            extract,
            dump,
        }
    }

    /// The record it was moved to is erased.
    async fn erased() -> Self {
        let since = Box::pin(Self::moved()).await;
        since.erases(0).await;
        journalled(&since.db, &since.place, "clinical").await;
        since
    }

    /// Erases one of the two records: 0 is the one it was moved to, 1 the one it was written in.
    async fn erases(&self, which: usize) {
        let ehr = self.moving.both[which].ehr;
        self.svc.admin_ehr_delete(ehr).await.expect("erased");
    }

    /// Brings the first record back by name from the dump, and holds what the load did to
    /// what it says: the document has no content here and is reported.
    async fn first_comes_back_empty(&self) {
        let (first, moved) = (self.moving.both[1].ehr, self.moving.document);
        let named = [first.0, moved];
        let loaded = self.svc.load_bringing_back(&self.dump, &named).await;
        let loaded = loaded.expect("the load");
        let content = left(&self.db, &[moved]).await;
        assert_eq!(content, (0, 0), "the document has no content here");
        let back = BTreeSet::from([first.0]);
        assert_eq!(loaded.brought_back, back, "its record is back");
        let moved = moved.to_string();
        let told = loaded.erased.iter().any(|one| one.entity_id == moved);
        assert!(told, "{:?}", loaded.erased);
        std::fs::remove_dir_all(&self.dump).expect("the archive is removed");
    }
}

/// The store that was restored knows nothing of the document. The replay registers it with
/// the time of its line.
#[tokio::test]
async fn a_replay_registers_a_document_the_backup_lacks() {
    let since = Since::erased().await;
    let done = restored(&since.copy, &since.place, "clinical").await;
    assert!(!done.contains(&Standing::Failed), "{done:?}");
    let lines = journal(&since.place, "clinical").read(1).expect("it reads");
    let line = lines
        .iter()
        .rfind(|line| {
            let sealed = line.sealed.as_ref();
            sealed.is_some_and(|act| act.object == since.moving.document)
        })
        .expect("its line");
    let at = registered(&since.copy.pool(), since.moving.document).await;
    let at = at.expect("the register holds it");
    assert_eq!(at.as_microsecond(), line.open.at.as_microsecond());
}

/// The extract of the first record is refused, into a new EHR and into one that is here, with
/// the answer for a document another EHR holds. The access log says what it was.
#[tokio::test]
async fn an_extract_brings_no_erased_document_back() {
    let since = Since::erased().await;
    restored(&since.copy, &since.place, "clinical").await;
    let pool = since.copy.pool();
    let (svc, trail) = recording(plain(&since.copy), &pool).await;
    let moved = since.moving.document;
    let in_use = format!("versioned object {moved} already exists in another EHR");

    let imported = svc
        .import_ehr(None, received(&since.extract), &Unscoped)
        .await;
    assert_eq!(left(&since.copy, &[moved]).await, (0, 0), "a new EHR");
    assert_eq!(refusal(imported).1, in_use);
    let here = create_ehr(&svc).await;
    let imported = Box::pin(svc.import_ehr_extract(here, received(&since.extract), &Unscoped));
    let imported = imported.await;
    assert_eq!(left(&since.copy, &[moved]).await, (0, 0), "one here");
    assert_eq!(refusal(imported).1, in_use);

    drained(svc, trail).await;
    let noted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_trail WHERE resource_id LIKE 'erased-document-id:%'",
    )
    .fetch_one(&pool)
    .await
    .expect("the access records");
    assert_eq!(noted, 2);
}

/// A dump from before the move brings the first record, with the document as the erasure
/// leaves one, and the operator is told.
#[tokio::test]
async fn a_load_leaves_the_content_of_an_erased_document_out() {
    let since = Since::erased().await;
    restored(&since.copy, &since.place, "clinical").await;
    let svc = plain(&since.copy);
    let loaded = svc.load_bringing_back(&since.dump, &[]).await;
    let loaded = loaded.expect("the load");
    let moved = since.moving.document;
    assert_eq!(left(&since.copy, &[moved]).await, (0, 0));
    let (held, versions): (bool, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM clinical.ehr WHERE id = $1), \
                (SELECT count(*) FROM clinical.version WHERE vo_id = $2)",
    )
    .bind(since.moving.both[1].ehr)
    .bind(moved)
    .fetch_one(&since.copy.pool())
    .await
    .expect("the record");
    assert!(held, "the record is loaded: {:?}", loaded.reports);
    assert_eq!(versions, 1, "its place is kept, as a deleted one");
    let told: BTreeSet<&str> = loaded.erased.iter().map(|r| &*r.entity_id).collect();
    let (moved, erased) = (moved.to_string(), since.moving.both[0].ehr.to_string());
    assert_eq!(told, BTreeSet::from([&*moved, &*erased]));
    std::fs::remove_dir_all(&since.dump).expect("the archive is removed");
}

/// Where the content cannot be left out, that one record is refused and named with its
/// document, and the rest of the archive loads.
#[tokio::test]
async fn a_record_whose_erased_document_stays_full_is_refused_alone() {
    let since = Since::erased().await;
    restored(&since.copy, &since.place, "clinical").await;
    let pool = since.copy.pool();
    // Without it a decision to leave a document empties nothing.
    sqlx::query("DROP TRIGGER moved_document_erased ON clinical.undone_merge_decision")
        .execute(&pool)
        .await
        .expect("the trigger is dropped");
    let svc = plain(&since.copy);
    let loaded = svc.load_bringing_back(&since.dump, &[]).await;
    let loaded = loaded.expect("the load goes on");
    let (first, moved) = (since.moving.both[1].ehr, since.moving.document);
    let held: Vec<EhrId> = sqlx::query_scalar("SELECT id FROM clinical.ehr WHERE id = ANY($1)")
        .bind([first, since.beside])
        .fetch_all(&pool)
        .await
        .expect("the records");
    assert_eq!(held, [since.beside], "{:?}", loaded.reports);
    assert_eq!(left(&since.copy, &[moved]).await, (0, 0));
    let refused = loaded
        .reports
        .iter()
        .find(|one| one.entity_id == first.to_string());
    let why = refused
        .and_then(|one| one.error.as_deref())
        .expect("its report");
    assert!(
        why.contains(&moved.to_string()) && why.contains(&first.to_string()),
        "{why}"
    );
    let told = loaded
        .erased
        .iter()
        .any(|one| one.entity_id == moved.to_string());
    assert!(!told, "nothing was left out: {:?}", loaded.erased);
    std::fs::remove_dir_all(&since.dump).expect("the archive is removed");
}

/// The first record was erased too, and an operator brings it back by name from a dump of
/// before the move. Its document was another person's, so the name does not reach it, and
/// its own id loads nothing.
#[tokio::test]
async fn a_record_that_is_brought_back_comes_without_its_erased_document() {
    let since = Since::erased().await;
    since.erases(1).await;
    since.first_comes_back_empty().await;
}

/// The same where the first record was erased before the one the document went to.
#[tokio::test]
async fn a_record_erased_first_is_brought_back_without_its_erased_document() {
    let since = Since::moved().await;
    since.erases(1).await;
    since.erases(0).await;
    since.first_comes_back_empty().await;
}

/// The load leaves the document out and keeps the time it was erased at.
#[tokio::test]
async fn a_load_keeps_when_a_document_was_erased() {
    let since = Since::erased().await;
    since.erases(1).await;
    let pool = since.db.pool();
    let before = registered(&pool, since.moving.document).await;
    assert!(before.is_some(), "it is registered");
    since.first_comes_back_empty().await;
    assert_eq!(registered(&pool, since.moving.document).await, before);
}

/// Both records are erased in one call. The document was of the second person, so it is held
/// apart from its first record, here and on a store that is restored.
#[tokio::test]
async fn a_document_of_two_records_erased_at_once_is_registered() {
    let since = Since::moved().await;
    let both = since.moving.both.each_ref().map(|one| one.ehr);
    let erased = since.svc.admin_ehr_delete_all(Some(&both)).await;
    assert_eq!(erased.expect("erased"), 2);
    let moved = since.moving.document;
    assert!(registered(&since.db.pool(), moved).await.is_some(), "here");
    journalled(&since.db, &since.place, "clinical").await;
    restored(&since.copy, &since.place, "clinical").await;
    assert!(
        registered(&since.copy.pool(), moved).await.is_some(),
        "restored"
    );
    since.first_comes_back_empty().await;
}

/// The first record is gone when the second is erased. The document has a line all the same,
/// so a store that is restored registers it.
#[tokio::test]
async fn a_document_whose_first_record_is_gone_has_its_line() {
    let since = Since::moved().await;
    since.erases(1).await;
    since.erases(0).await;
    journalled(&since.db, &since.place, "clinical").await;
    restored(&since.copy, &since.place, "clinical").await;
    let held = registered(&since.copy.pool(), since.moving.document).await;
    assert!(held.is_some(), "the line of the document registers it");
}

/// A caller had given the id of an EHR that was erased later to a document of another record
/// too. The line of the EHR leaves that document alone, and the operator is told.
#[tokio::test]
async fn the_line_of_an_ehr_empties_no_document_of_the_same_id() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let svc = plain(&db);
    let elsewhere = testkit::db().await.expect("testkit database");
    let away = plain(&elsewhere);
    let source = create_ehr(&away).await;
    let written = document(&write(&away, source, "Of The Other").await);
    let extract = away.export_ehr(source, &Unscoped).await.expect("exported");
    let twice = Uuid::now_v7();
    let extract = extract
        .to_string()
        .replace(&written.to_string(), &twice.to_string());
    let extract: Value = serde_json::from_str(&extract).expect("an extract");
    let other = EhrId(Uuid::now_v7());
    svc.import_ehr(Some(other), received(&extract), &Unscoped)
        .await
        .expect("imported");
    assert_eq!(left(&db, &[twice]).await.1, 1, "it stands");
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");

    let svc = plain(&db);
    create_under(&svc, EhrId(twice)).await;
    svc.admin_ehr_delete(EhrId(twice)).await.expect("erased");
    journalled(&db, &place, "clinical").await;
    let done = restored(&copy, &place, "clinical").await;
    let (content, stands) = left(&copy, &[twice]).await;
    assert!(content > 0 && stands == 1, "the document is another's");
    assert_eq!(done, [Standing::OtherKind]);
}

/// The line of a document leaves an EHR of the same id alone, and the operator is told.
#[tokio::test]
async fn the_line_of_a_document_erases_no_ehr_of_the_same_id() {
    let since = Since::erased().await;
    let ehr = EhrId(since.moving.document);
    create_under(&plain(&since.copy), ehr).await;
    let done = restored(&since.copy, &since.place, "clinical").await;
    let held: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM clinical.ehr WHERE id = $1)")
        .bind(ehr)
        .fetch_one(&since.copy.pool())
        .await
        .expect("the EHR");
    assert!(held, "the EHR is another's");
    assert!(done.contains(&Standing::OtherKind), "{done:?}");
}

/// Takes the id of its EHR out of the manifest of `extract`, which may lack it (RM
/// `ehr_extract`, `EXTRACT_ENTITY_MANIFEST.ehr_id` 0..1).
fn unnamed(extract: &mut Value) {
    let entity = extract
        .pointer_mut("/specification/manifest/entities/0")
        .and_then(Value::as_object_mut)
        .expect("its entity");
    entity.remove("ehr_id").expect("it named its EHR");
}

/// The extract of an erased EHR is refused under every id with the very answer it gets while
/// the EHR is here, also when only the `owner_id` of its objects says whose it is, and the
/// access log names the EHR.
#[tokio::test]
async fn an_extract_of_an_erased_ehr_is_refused_under_another_id() {
    let (_db, pool, svc) = repository().await;
    let (svc, trail) = recording(svc, &pool).await;
    let (source, _) = seed_extract_ehr(&svc).await;
    let mut extract = svc.export_ehr(source, &Unscoped).await.expect("exported");
    let other = EhrId(Uuid::now_v7());
    let here = create_ehr(&svc).await;
    let in_use = svc.import_ehr(Some(other), received(&extract), &Unscoped);
    let in_use = refusal(in_use.await);
    let in_use_here = svc.import_ehr_extract(here, received(&extract), &Unscoped);
    let in_use_here = refusal(Box::pin(in_use_here).await);
    svc.admin_ehr_delete(source).await.expect("erased");

    let imported = svc
        .import_ehr(Some(other), received(&extract), &Unscoped)
        .await;
    assert_eq!(refusal(imported), in_use);
    let imported = Box::pin(svc.import_ehr_extract(here, received(&extract), &Unscoped)).await;
    assert_eq!(refusal(imported), in_use_here);

    unnamed(&mut extract);
    let imported = svc
        .import_ehr(Some(other), received(&extract), &Unscoped)
        .await;
    assert_eq!(refusal(imported), in_use, "its objects name it");
    drained(svc, trail).await;
    let noted: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT ehr_id::text, count(*) FROM audit.access_trail \
          WHERE resource_id LIKE 'erased-ehr-id:%' GROUP BY ehr_id",
    )
    .fetch_all(&pool)
    .await
    .expect("the access records");
    assert_eq!(noted, [(Some(source.to_string()), 3)]);
}

/// The manifest names one EHR and the objects another, so nobody can say whose extract it is.
#[tokio::test]
async fn an_extract_that_names_two_ehrs_is_refused() {
    let (_db, _pool, svc) = repository().await;
    let (source, _) = seed_extract_ehr(&svc).await;
    let mut extract = svc.export_ehr(source, &Unscoped).await.expect("exported");
    svc.admin_ehr_delete(source).await.expect("erased");
    let named = Uuid::now_v7().to_string();
    *extract
        .pointer_mut("/specification/manifest/entities/0/ehr_id")
        .expect("its manifest names it") = Value::from(named.clone());
    let other = EhrId(Uuid::now_v7());
    let imported = svc
        .import_ehr(Some(other), received(&extract), &Unscoped)
        .await;
    let refused = imported.expect_err("two words for one EHR");
    let ServiceError::BadRequest(why) = &refused else {
        panic!("{refused:?}");
    };
    for read in ["different EHRs", "owner_id", &*named, &*source.to_string()] {
        assert!(why.message.contains(read), "{read}: {}", why.message);
    }
}

/// An extract of a system whose EHR ids are no UUIDs names no EHR of this server.
#[tokio::test]
async fn an_extract_whose_owner_is_no_uuid_is_taken() {
    let (_db, _pool, svc) = repository().await;
    let (source, _) = seed_extract_ehr(&svc).await;
    let mut extract = svc.export_ehr(source, &Unscoped).await.expect("exported");
    svc.admin_ehr_delete(source).await.expect("erased");
    unnamed(&mut extract);
    let extract = extract
        .to_string()
        .replace(&source.to_string(), "record-7.hospital.example");
    let extract: Value = serde_json::from_str(&extract).expect("an extract");
    let other = EhrId(Uuid::now_v7());
    svc.import_ehr(Some(other), received(&extract), &Unscoped)
        .await
        .expect("it is taken as it comes");
}

/// The store as an earlier candidate left it: without the register.
async fn of_a_candidate(pool: &PgPool) {
    for statement in [
        "DROP FUNCTION clinical.moved_document_registered() CASCADE",
        "DROP TABLE clinical.document_deletion",
    ] {
        sqlx::query(statement).execute(pool).await.expect("dropped");
    }
}

/// Runs the migration that makes the register on `pool`.
async fn upgraded(pool: &PgPool) {
    let file = include_str!("../../migrations/clinical/0055_document_deletion.sql");
    let statements = format!("SET search_path = clinical, ext, public; {file}; RESET search_path");
    sqlx::raw_sql(sqlx::AssertSqlSafe(statements))
        .execute(pool)
        .await
        .expect("the migration runs");
}

/// A document that was erased under an earlier candidate is in the register after the upgrade
/// where its first record still names it.
#[tokio::test]
async fn an_upgrade_registers_the_documents_a_record_still_names() {
    let since = Since::erased().await;
    let pool = since.db.pool();
    of_a_candidate(&pool).await;
    upgraded(&pool).await;
    assert!(registered(&pool, since.moving.document).await.is_some());
}

/// Where the first record was erased as well, the line of the document alone names it, and
/// the server registers it when it starts.
#[tokio::test]
async fn a_start_registers_the_documents_only_the_journal_names() {
    let since = Since::erased().await;
    let pool = since.db.pool();
    let first = since.moving.both[1].ehr;
    since.svc.admin_ehr_delete(first).await.expect("erased");
    journalled(&since.db, &since.place, "clinical").await;
    of_a_candidate(&pool).await;
    upgraded(&pool).await;
    assert_eq!(registered(&pool, since.moving.document).await, None);
    let store = opened(&pool_of(&since.db, "clinical"), &since.place, "clinical");
    assert_eq!(store.register_documents().await.expect("registered"), 1);
    assert!(registered(&pool, since.moving.document).await.is_some());
    assert_eq!(store.register_documents().await.expect("registered"), 0);
}
