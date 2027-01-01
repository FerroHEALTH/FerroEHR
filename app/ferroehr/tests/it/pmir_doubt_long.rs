// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record two patients can be of that has more versions than a list of it names (#8847):
//! what is decided on it rests on the whole record. No openEHR spec governs it: our own
//! design.

use openehr_base::prelude::ObjectVersionId;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixtures::{composition, deleting, uv};
use crate::pmir_doubt::Two;
use crate::pmir_doubt_back::takes_back;
use crate::pmir_doubt_sorted::{document, empties, moves, nobody_can_tell, object, told};
use crate::pmir_person::consumer;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use openehr_its::rest::generated::common::UpdateVersion;
use openehr_its::rest::generated::ehr::Versionable;

/// Writes `count` documents into `ehr` with one CONTRIBUTION; their versions.
async fn documents(svc: &FerroEhrService, ehr: EhrId, count: usize) -> Vec<String> {
    let one: UpdateVersion<Versionable> = uv(&composition("one of many"), "249", None);
    let one = serde_json::to_value(one).expect("the version writes");
    let audit = one["commit_audit"].clone();
    let versions: Vec<Value> = vec![one; count];
    let body = json!({ "versions": versions, "audit": audit });
    let committed = svc
        .ehr_contribution_commit(ehr, body, false, &Unscoped)
        .await
        .expect("committed");
    let uid = committed.meta.expect("a CONTRIBUTION").uid;
    let contribution = svc
        .ehr_contribution(ehr, uid.parse().expect("its id"), false)
        .await
        .expect("it reads")
        .body;
    let versions = contribution["versions"].as_array().expect("versions");
    versions
        .iter()
        .map(|version| version["id"]["value"].as_str().expect("an id").to_owned())
        .collect()
}

#[tokio::test]
async fn a_long_record_is_emptied_and_its_document_comes_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    for version in documents(&svc, two.ehr, 255).await {
        let gone: ObjectVersionId = version.parse().expect("a version id");
        let request = deleting(Some(gone.clone()));
        Box::pin(svc.delete_composition(two.ehr, &gone, request, &Unscoped))
            .await
            .expect("deleted");
    }
    let last = object(&document(&svc, two.ehr).await);
    let own = nobody_can_tell(&svc, &two).await;
    let refused = empties(&svc, two.ehr).await.expect_err("one stands in it");
    assert!(
        refused.to_string().contains("(1)"),
        "it says how many: {refused}"
    );

    moves(&svc, two.ehr, &[last], Some(own))
        .await
        .expect("moved");
    let record = empties(&svc, two.ehr).await.expect("none stands in it");
    assert!(record.truncated, "the list has an end");
    assert_eq!(record.to_do, None);
    assert!(!told(&svc, own).await, "the doubt ended");
    takes_back(&svc, two.ehr, &[last])
        .await
        .expect("it comes back");
    assert!(told(&svc, own).await, "one of theirs can stand there");
}

#[tokio::test]
async fn a_document_the_list_does_not_reach_is_moved() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    documents(&svc, two.ehr, 505).await;
    let last = object(&document(&svc, two.ehr).await);
    let own = nobody_can_tell(&svc, &two).await;
    let record = moves(&svc, two.ehr, &[last], Some(own))
        .await
        .expect("it is named by its id");
    assert!(record.truncated, "the list has an end");
    let refused = empties(&svc, two.ehr).await.expect_err("many stand in it");
    assert!(
        matches!(refused, ServiceError::Conflict(_)) && refused.to_string().contains("(505)"),
        "it says how many: {refused}"
    );
    let unknown = moves(&svc, two.ehr, &[Uuid::now_v7()], Some(own)).await;
    assert!(
        matches!(unknown, Err(ServiceError::NotFound(..))),
        "{unknown:?}"
    );
}
