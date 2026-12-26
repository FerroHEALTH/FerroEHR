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
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::object::EhrObject;

use crate::admin_fixture::{archive_dir, repository, seed_full_ehr};
use crate::fixtures::{composition, create_ehr, create_ehr_for_party, uid, uv};
use crate::patient_list::{FEMALE, page, patient, request, service};
use crate::policy_fixtures::create;
use crate::whole_repository::WholeRepository as _;

/// Since when `ehr` is archived, which its patient-list row and the read
/// of whom it is about say alike.
async fn archived_at(svc: &FerroEhrService, ehr: EhrId) -> Option<jiff::Timestamp> {
    let mut one = request(None, None, 1);
    one.ehr_id = Some(ehr);
    let listed = page(svc, &one).await;
    let row = listed
        .entries
        .first()
        .expect("the EHR is listed")
        .ehr
        .archived_at;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(
        about.archived_at, row,
        "the read of the subject and the row say the same"
    );
    row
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

#[tokio::test]
async fn a_loaded_ehr_keeps_the_mark_of_the_one_exported() {
    let (_source_db, _source_pool, source) = repository().await;
    let (_target_db, _target_pool, target) = repository().await;
    let archived = seed_full_ehr(&source).await;
    let kept = seed_full_ehr(&source).await;
    source.archive_ehrs(&[archived]).await.expect("archive");
    let since = archived_at(&source, archived).await;
    assert!(since.is_some());

    let dir = archive_dir();
    let exported = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("export");
    assert!(exported.is_empty(), "every EHR is exported: {exported:?}");
    let loaded = target.load_ehrs(dir).await.expect("load");
    assert!(loaded.is_empty(), "every EHR is loaded: {loaded:?}");

    assert_eq!(archived_at(&target, archived).await, since);
    assert_eq!(archived_at(&target, kept).await, None);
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

/// A patient the search does not find gets a second record.
#[tokio::test]
async fn a_search_finds_a_patient_whose_person_is_archived() {
    let (db, svc) = service().await;
    let (person, _) = create(
        &svc,
        PartyKind::Person,
        &patient("Ada Voorbeeld", "1971-03-04", FEMALE),
    )
    .await
    .expect("the patient is created");
    let ehr = create_ehr_for_party(&svc, person).await;
    let searches = [
        request(Some("voorb"), None, 25),
        request(None, Some("1971-03-04"), 25),
    ];

    svc.archive_parties(&[person]).await.expect("archive");
    for search in &searches {
        let found = page(&svc, search).await;
        let ehrs: Vec<EhrId> = found.entries.iter().map(|entry| entry.ehr.id).collect();
        assert_eq!(ehrs, vec![ehr], "{search:?}");
        assert!(
            found
                .entries
                .iter()
                .all(|entry| entry.person_archived_at.is_some()),
            "the row says that the person is archived: {search:?}"
        );
        let mut without = search.clone();
        without.filter.not_archived = true;
        let left = page(&svc, &without).await;
        assert!(left.entries.is_empty() && left.total == 0, "{without:?}");
    }

    sqlx::query("UPDATE party.vo_head SET restricted_at = now() WHERE vo_id = $1")
        .bind(person)
        .execute(&db.pool())
        .await
        .expect("the person is restricted");
    for search in &searches {
        let found = page(&svc, search).await;
        assert!(
            found.entries.is_empty(),
            "a restricted person is not found, archived or not: {search:?}"
        );
    }
}

#[tokio::test]
async fn a_list_without_the_archived_ehrs_counts_the_others_alone() {
    let (_db, _pool, svc) = repository().await;
    let archived = seed_full_ehr(&svc).await;
    let kept = seed_full_ehr(&svc).await;
    svc.archive_ehrs(&[archived]).await.expect("archive");

    let all = page(&svc, &request(None, None, 25)).await;
    assert_eq!(all.total, 2);
    let mut without = request(None, None, 25);
    without.filter.not_archived = true;
    let listed = page(&svc, &without).await;
    let ehrs: Vec<EhrId> = listed.entries.iter().map(|entry| entry.ehr.id).collect();
    assert_eq!((ehrs, listed.total), (vec![kept], 1));
}
