// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract does not bring back an EHR that was erased here (GDPR Art. 17). No
//! openEHR spec governs a physical deletion: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::withdrawals::access::State;
use openehr_rm::prelude::Extract;
use serde_json::Value;
use uuid::Uuid;

use crate::admin_fixture::repository;
use crate::fixtures::seed_extract_ehr;
use crate::journal_replay::{begun, newest};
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
        assert!(
            matches!(checked.refusal, Some(ServiceError::Conflict(_))),
            "the dry run for {named:?}"
        );
        let imported = svc.import_ehr(named, received(&extract), &Unscoped).await;
        assert!(!is_held(&svc, ehr).await, "the erased EHR, for {named:?}");
        let refused = imported.expect_err("the import is refused");
        assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
        assert!(refused.message().contains("erased"), "{refused:?}");
    }
    let other = EhrId(Uuid::now_v7());
    svc.import_ehr(Some(other), received(&extract), &Unscoped)
        .await
        .expect("another id is free");
    assert!(is_held(&svc, other).await);
    assert!(!is_held(&svc, ehr).await);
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
