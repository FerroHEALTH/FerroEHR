// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract does not bring back an EHR that was erased here (GDPR Art. 17), also
//! not into an EHR created under its id since, and the answer does not say that it was
//! erased. No openEHR spec governs an import after a physical deletion: our own design.

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Clash;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::withdrawals::access::State;
use openehr_rm::prelude::Extract;
use serde_json::Value;
use uuid::Uuid;

use crate::admin_fixture::{archive_dir, repository};
use crate::extract_parties::{anyone, extract, extract_of, party, stored};
use crate::fixtures::seed_extract_ehr;
use crate::journal_replay::{begun, newest};
use crate::operator_acts::{drained, recording};
use crate::whole_repository::WholeRepository as _;
use crate::withdrawals::Place;

fn received(extract: &Value) -> Extract {
    openehr_its::json::from_canonical_value(extract).expect("an extract")
}

/// The extract of an EHR that is erased since, with the id it had.
async fn extract_of_an_erased_ehr(svc: &FerroEhrService) -> (EhrId, Value) {
    let (ehr, _) = seed_extract_ehr(svc).await;
    let extract = svc.export_ehr(ehr, &Unscoped).await.expect("exported");
    svc.admin_ehr_delete(ehr).await.expect("erased");
    (ehr, extract)
}

/// The kind and the message of the `409` that `refused` is.
fn refusal(refused: &ServiceError) -> (Clash, String) {
    match refused {
        ServiceError::Conflict(clash) => (clash.kind, clash.message.clone()),
        other => panic!("no conflict: {other:?}"),
    }
}

/// The refusal of an import under the id of `ehr`, whether it is held or was erased.
fn taken(ehr: EhrId) -> (Clash, String) {
    let message = format!("the EHR id {ehr} cannot be used for an import here");
    (Clash::DuplicateEhrId, message)
}

/// An EHR created under an id its caller names.
async fn created(svc: &FerroEhrService) -> EhrId {
    let ehr = EhrId(Uuid::now_v7());
    Box::pin(svc.create_ehr_with_id_meta(ehr, WriteRequest::new(None)))
        .await
        .expect("a new id is free");
    ehr
}

async fn is_held(svc: &FerroEhrService, ehr: EhrId) -> bool {
    let known = svc.admin_ehr_existence(&[ehr]).await.expect("reads");
    matches!(known.first(), Some((_, Existence::Exists)))
}

/// RM common master06 §Copying, Case 1 re-uses the source id, which is the id of the
/// erased EHR: the import and its dry run are refused, whether the extract or the caller
/// names it. Under another id the extract is another EHR.
#[tokio::test]
async fn an_extract_brings_no_erased_ehr_back() {
    let (_db, _pool, svc) = repository().await;
    let (ehr, extract) = extract_of_an_erased_ehr(&svc).await;
    for named in [None, Some(ehr)] {
        let checked = svc
            .check_import(named, received(&extract), &Unscoped)
            .await
            .expect("the dry run answers");
        assert_eq!(
            refusal(&checked.refusal.expect("the dry run refuses")),
            taken(ehr)
        );
        let imported = svc.import_ehr(named, received(&extract), &Unscoped).await;
        assert!(!is_held(&svc, ehr).await, "the erased EHR, for {named:?}");
        let refused = imported.expect_err("the import is refused");
        assert_eq!(refusal(&refused), taken(ehr), "for {named:?}");
    }
    let other = EhrId(Uuid::now_v7());
    svc.import_ehr(Some(other), received(&extract), &Unscoped)
        .await
        .expect("another id is free");
    assert!(is_held(&svc, other).await);
    assert!(!is_held(&svc, ehr).await);
}

/// A caller learns no more of an erased EHR than of one that is here: an import and its
/// dry run answer alike. The access log says which it was.
#[tokio::test]
async fn the_refusal_does_not_say_that_the_ehr_was_erased() {
    let (_db, pool, svc) = repository().await;
    let (svc, trail) = recording(svc, &pool).await;
    let (erased, held) = (created(&svc).await, created(&svc).await);
    svc.admin_ehr_delete(erased).await.expect("erased");
    for ehr in [erased, held] {
        let checked = svc
            .check_import(Some(ehr), extract(&[]), &Unscoped)
            .await
            .expect("the dry run answers");
        let imported = svc.import_ehr(Some(ehr), extract(&[]), &Unscoped).await;
        for refused in [checked.refusal, imported.err()] {
            assert_eq!(refusal(&refused.expect("a refusal")), taken(ehr));
        }
        assert_eq!(is_held(&svc, ehr).await, ehr == held);
    }
    drained(svc, trail).await;
    let noted: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT ehr_id::text, count(*) FROM audit.access_trail \
          WHERE resource_id LIKE 'erased-ehr-id:%' GROUP BY ehr_id",
    )
    .fetch_all(&pool)
    .await
    .expect("the access records");
    assert_eq!(noted, [(Some(erased.to_string()), 2)]);
}

/// ITS-REST `PUT /ehr/{ehr_id}` answers `201` for the id of a deleted EHR, since `409`
/// names an existing one alone. The new EHR takes no extract, which could be the erased
/// record.
#[tokio::test]
async fn an_ehr_created_under_the_id_of_an_erased_one_takes_no_extract() {
    let (db, _pool, svc) = repository().await;
    let ehr = created(&svc).await;
    svc.admin_ehr_delete(ehr).await.expect("erased");
    Box::pin(svc.create_ehr_with_id_meta(ehr, WriteRequest::new(None)))
        .await
        .expect("the id of a deleted EHR is free for a create");
    let before = stored(&db).await;
    let carried = extract_of(&[party(Uuid::now_v7(), &anyone())]);
    let refused = Box::pin(svc.import_ehr_extract(ehr, carried, &Unscoped)).await;
    assert_eq!(stored(&db).await, before, "nothing is stored: {refused:?}");
    assert_eq!(refusal(&refused.expect_err("refused")), taken(ehr));
}

/// An EHR that an operator loaded again is the record itself, so it takes an extract as
/// any other EHR does.
#[tokio::test]
async fn an_ehr_that_was_loaded_again_takes_an_extract() {
    let (db, _pool, svc) = repository().await;
    let ehr = created(&svc).await;
    let dir = archive_dir();
    let dumped = svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(1));
    dumped.await.expect("dumped");
    svc.admin_ehr_delete(ehr).await.expect("erased");
    svc.load_bringing_back(&dir, &[ehr.0])
        .await
        .expect("loaded");
    assert!(is_held(&svc, ehr).await, "the EHR is back");
    let before = stored(&db).await;
    let carried = extract_of(&[party(Uuid::now_v7(), &anyone())]);
    Box::pin(svc.import_ehr_extract(ehr, carried, &Unscoped))
        .await
        .expect("the import");
    assert_eq!(stored(&db).await.1, before.1 + 1, "the PERSON came with it");
    std::fs::remove_dir_all(&dir).expect("the archive is removed");
}

/// A refused import leaves no party of its extract behind, and the same extract under
/// another id is a new EHR with its party.
#[tokio::test]
async fn a_refused_import_leaves_no_party_behind() {
    let (db, _pool, svc) = repository().await;
    let ehr = created(&svc).await;
    svc.admin_ehr_delete(ehr).await.expect("erased");
    let before = stored(&db).await;
    let person = party(Uuid::now_v7(), &anyone());
    let carried = || extract(std::slice::from_ref(&person));
    let refused = Box::pin(svc.import_ehr(Some(ehr), carried(), &Unscoped)).await;
    assert_eq!(stored(&db).await, before, "nothing is stored: {refused:?}");
    assert_eq!(refusal(&refused.expect_err("refused")), taken(ehr));

    let other = EhrId(Uuid::now_v7());
    Box::pin(svc.import_ehr(Some(other), carried(), &Unscoped))
        .await
        .expect("another id is free");
    assert_eq!(stored(&db).await.1, before.1 + 1, "the PERSON came with it");
}

/// The journal of withdrawals says that the record is erased, and after an import it is.
#[tokio::test]
async fn the_journal_and_the_store_agree_after_an_import() {
    let (_db, pool, svc) = repository().await;
    let place = Place::new();
    let store = begun(&pool, &place, "clinical").await;
    let (ehr, extract) = extract_of_an_erased_ehr(&svc).await;
    store.copy().await.expect("copied");
    let imported = svc.import_ehr(None, received(&extract), &Unscoped).await;
    store.copy().await.expect("copied");
    let line = newest(&place, "clinical");
    assert_eq!((line.object, &line.state), (ehr.0, &State::Erased));
    let now = store.now(ehr.0).await.expect("it reads");
    assert_eq!(now, line.state, "the store after {:?}", imported.err());
}
