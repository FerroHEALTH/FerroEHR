// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An archived EHR says so (#8224).
//!
//! AQL reads the hot tier alone, so an archived record answers a query as an
//! empty one does. The mark on the EHR tells the two apart: the archive sets
//! it, the restore clears it, and a write that brings one object back leaves
//! it. No openEHR spec governs storage tiering: our own design.

use sqlx::PgPool;

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::object::EhrObject;

use crate::admin_fixture::{archive_dir, repository, seed_full_ehr};
use crate::fixtures::{composition, create_ehr, record_notices, uid, uv};
use crate::whole_repository::WholeRepository as _;

/// Since when `ehr` is archived, as each answer that opens it says.
async fn archived_at(svc: &FerroEhrService, ehr: EhrId) -> Option<jiff::Timestamp> {
    record_notices(svc, ehr).await.archived_at
}

#[tokio::test]
async fn an_archived_ehr_says_since_when_until_it_is_restored() {
    let (_db, _pool, svc) = repository().await;
    let ehr = seed_full_ehr(&svc).await;
    let other = seed_full_ehr(&svc).await;
    assert_eq!(archived_at(&svc, ehr).await, None);

    svc.archive_ehrs(&[ehr]).await.expect("archive");
    let since = archived_at(&svc, ehr).await;
    assert!(since.is_some(), "an archived EHR carries the instant");
    assert_eq!(
        archived_at(&svc, other).await,
        None,
        "the other EHR does not"
    );

    svc.archive_ehrs(&[ehr]).await.expect("archive again");
    assert_eq!(
        archived_at(&svc, ehr).await,
        since,
        "archiving again keeps the instant"
    );

    svc.restore_archived_ehrs(&[ehr]).await.expect("restore");
    assert_eq!(archived_at(&svc, ehr).await, None);
}

/// The lists of such an EHR look complete, so the mark matters most here.
#[tokio::test]
async fn an_ehr_a_write_brought_back_in_part_stays_marked() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    svc.archive_ehrs(&[ehr]).await.expect("archive");
    let since = archived_at(&svc, ehr).await;
    assert!(since.is_some());

    svc.create_composition(ehr, uv(&composition("synthetic note"), "249", None))
        .await
        .expect("a new composition commits");
    assert_eq!(archived_at(&svc, ehr).await, since, "after a new object");

    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|read| read.body)
        .expect("the status reads");
    let preceding = uid(&status).to_owned();
    status
        .as_object_mut()
        .and_then(|members| members.remove("uid"))
        .expect("the status has a uid");
    Box::pin(svc.replace_ehr_status(ehr, uv(&status, "251", Some(&preceding))))
        .await
        .expect("the archived status is written");
    assert_eq!(archived_at(&svc, ehr).await, since, "after a thaw");
}

/// All or nothing: an id that names no EHR leaves every mark as it was.
#[tokio::test]
async fn a_restore_that_fails_leaves_the_mark() {
    let (_db, _pool, svc) = repository().await;
    let ehr = seed_full_ehr(&svc).await;
    svc.archive_ehrs(&[ehr]).await.expect("archive");
    let since = archived_at(&svc, ehr).await;
    assert!(since.is_some());

    svc.restore_archived_ehrs(&[ehr, EhrId(uuid::Uuid::now_v7())])
        .await
        .expect_err("one id names no EHR");
    assert_eq!(archived_at(&svc, ehr).await, since);
}

/// The archival travels with an EHR, and the mark of an undone merge does not:
/// the merge stands in the party store it came from, so the server that loads
/// the record could not decide on it (#8487).
#[tokio::test]
async fn a_loaded_ehr_keeps_its_archival_and_no_undone_merge() {
    let (_source_db, source_pool, source) = repository().await;
    let (_target_db, _target_pool, target) = repository().await;
    let archived = seed_full_ehr(&source).await;
    let kept = seed_full_ehr(&source).await;
    source.archive_ehrs(&[archived]).await.expect("archive");
    let since = archived_at(&source, archived).await;
    assert!(since.is_some());
    sqlx::query(
        "UPDATE ehr SET undone_merges = jsonb_build_object($1::text, $2::text) WHERE id = $3",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind("2026-12-20T08:30:00Z")
    .bind(kept)
    .execute(&source_pool)
    .await
    .expect("a merge of its patient waits for a decision");
    let undone = async |svc| record_notices(svc, kept).await.undone_merge_since;
    assert!(undone(&source).await.is_some());

    let dir = archive_dir();
    let exported = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("export");
    assert!(exported.is_empty(), "every EHR is exported: {exported:?}");
    let loaded = target.load_ehrs(dir).await.expect("load");
    assert!(loaded.is_empty(), "every EHR is loaded: {loaded:?}");

    assert_eq!(archived_at(&target, archived).await, since);
    assert_eq!(undone(&target).await, None);
    assert!(undone(&source).await.is_some());
}

/// Runs the statement by which the migration that adds the mark fills it.
async fn backfill(pool: &PgPool) {
    let migration = include_str!("../../migrations/clinical/0022_ehr_archived_at.sql");
    let (_, fill) = migration
        .split_once("UPDATE ehr e")
        .expect("the migration fills the mark");
    sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE ehr e{fill}")))
        .execute(pool)
        .await
        .expect("the backfill runs");
}

#[tokio::test]
async fn the_migration_marks_an_ehr_archived_before_it() {
    let (_db, pool, svc) = repository().await;
    let ehr = seed_full_ehr(&svc).await;
    let other = seed_full_ehr(&svc).await;
    svc.archive_ehrs(&[ehr]).await.expect("archive");
    let since = archived_at(&svc, ehr).await;
    assert!(since.is_some());
    sqlx::query("UPDATE ehr SET archived_at = NULL")
        .execute(&pool)
        .await
        .expect("an EHR archived without a mark");

    backfill(&pool).await;
    assert_eq!(archived_at(&svc, ehr).await, since);
    assert_eq!(archived_at(&svc, other).await, None);
}
