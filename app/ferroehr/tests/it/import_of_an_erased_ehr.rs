// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The id of an EHR that was erased here (GDPR Art. 17) stays taken: neither an EHR
//! Extract nor a create with that id brings the record back, and the answer does not
//! say that it was erased. No openEHR spec governs a physical deletion: our own design.

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Clash;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::withdrawals::access::State;
use openehr_rm::prelude::Extract;
use serde_json::Value;
use uuid::Uuid;

use crate::admin_fixture::repository;
use crate::extract_parties::{anyone, extract, party, stored};
use crate::fixtures::seed_extract_ehr;
use crate::journal_replay::{begun, newest};
use crate::operator_acts::{drained, recording};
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

/// The refusal of a new EHR under the id of `ehr`, whether it is held or was erased.
fn taken(ehr: EhrId) -> (Clash, String) {
    let message = format!("the EHR id {ehr} cannot be used for a new EHR here");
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

/// A caller learns no more of an erased EHR than of one that is here: an import, its dry
/// run and a create answer alike. The access log says which it was.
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
        let put = Box::pin(svc.create_ehr_with_id_meta(ehr, WriteRequest::new(None))).await;
        for refused in [checked.refusal, imported.err(), put.err()] {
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
    assert_eq!(noted, [(Some(erased.to_string()), 3)]);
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
