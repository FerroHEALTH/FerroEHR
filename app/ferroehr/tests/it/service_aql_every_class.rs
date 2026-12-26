// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `VERSION` with no class below it, executed against a real `PostgreSQL` 19
//! (shared testkit harness, #8126).
//!
//! AQL's grammar leaves the containment of a class expression optional
//! (QUERY master03 §Containment), so `EHR e CONTAINS VERSION v` answers the
//! versions of every versioned object the EHR holds.

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use openehr_base::prelude::ObjectVersionId;

use crate::fixtures::{composition, create_ehr, deleting, folder, uv, vo_of};

/// The rows `aql` answers, over the EHR `ehr` or over every one.
async fn rows(svc: &FerroEhrService, aql: &str, ehr: Option<EhrId>, params: Value) -> Vec<Value> {
    let request = AqlQueryRequest {
        ehr_ids: ehr.into_iter().collect(),
        parameters: serde_json::from_value(params).expect("query parameters"),
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("a result set")["rows"]
        .as_array()
        .expect("rows array")
        .clone()
}

/// The first cell of every row of `aql`, sorted.
async fn uids(svc: &FerroEhrService, aql: &str, ehr: Option<EhrId>) -> Vec<String> {
    let mut cells: Vec<String> = rows(svc, aql, ehr, json!({}))
        .await
        .iter()
        .map(|row| row[0].as_str().expect("a version uid").to_owned())
        .collect();
    cells.sort();
    cells
}

/// The version uids `VERSION v<scope>` answers with each class of versioned
/// object named below it in turn, sorted.
async fn by_class(svc: &FerroEhrService, scope: &str, ehr: Option<EhrId>) -> Vec<String> {
    let mut found = Vec::new();
    for class in ["COMPOSITION", "EHR_STATUS", "EHR_ACCESS"] {
        let aql =
            format!("SELECT v/uid/value FROM EHR e CONTAINS VERSION v{scope} CONTAINS {class} o");
        found.extend(uids(svc, &aql, ehr).await);
    }
    found.sort();
    found
}

/// With no class named, the latest version of every object of the EHR is
/// answered, those the classes answer one by one, over one EHR and over all.
#[tokio::test]
async fn a_version_without_a_class_answers_every_class_of_object() {
    let (_db, svc) = crate::fixtures::service().await;
    let first = create_ehr(&svc).await;
    let second = create_ehr(&svc).await;
    let mut committed = Vec::new();
    for ehr in [first, second] {
        let created = svc
            .create_composition(ehr, uv(&composition("every class"), "249", None))
            .await
            .expect("a composition commits");
        committed.push(created.version_uid());
    }
    for ehr in [Some(first), None] {
        let every = uids(
            &svc,
            "SELECT v/uid/value FROM EHR e CONTAINS VERSION v",
            ehr,
        )
        .await;
        assert!(every.contains(&committed[0]), "{ehr:?}: {every:?}");
        assert_eq!(every, by_class(&svc, "", ehr).await, "{ehr:?}");
        let expected = u64::try_from(every.len()).expect("a count");
        let counted = "SELECT COUNT(*) FROM EHR e CONTAINS VERSION v";
        assert_eq!(
            rows(&svc, counted, ehr, json!({})).await,
            [json!([expected])],
            "{ehr:?}"
        );
    }
}

/// `ALL_VERSIONS`, a standard predicate and every other `VERSION` path hold
/// without a class too, and so does the version that deletes an object.
///
/// That one has no content, so naming its class leaves it out.
#[tokio::test]
async fn the_scopes_hold_and_a_deleting_version_is_answered() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let v1 = svc
        .create_composition(ehr, uv(&composition("deleted later"), "249", None))
        .await
        .expect("a composition commits")
        .version_uid();
    let current: ObjectVersionId = v1.parse().expect("a version uid");
    Box::pin(svc.delete_composition(ehr, &current, deleting(Some(current.clone())), &Unscoped))
        .await
        .expect("the composition deletes");

    let history = "SELECT v/uid/value, v/lifecycle_state/defining_code/code_string, \
                          v/commit_audit/change_type/value \
                   FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
                   ORDER BY v/commit_audit/time_committed/value DESC LIMIT 2";
    let latest = rows(&svc, history, Some(ehr), json!({})).await;
    assert_eq!(latest[0][1], "523", "{latest:?}");
    assert_eq!(latest[0][2], "deleted", "{latest:?}");
    assert_eq!(latest[1], json!([v1, "532", "creation"]));

    let one = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v[uid/value = $uid]";
    assert_eq!(
        rows(&svc, one, Some(ehr), json!({ "uid": v1 })).await,
        [json!([v1])]
    );
    let of_object = "SELECT vo/uid/value, v/uid/value FROM EHR e \
         CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] \
         WHERE vo/uid/value = $vo";
    let versions = rows(&svc, of_object, Some(ehr), json!({ "vo": vo_of(&v1) })).await;
    assert_eq!(versions.len(), 2, "both versions: {versions:?}");
}

/// Every `VERSION` path the book lists ("VERSION paths") answers without a
/// class what it answers with the class of the object named.
#[tokio::test]
async fn every_version_path_answers_as_it_does_below_a_class() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let uid = svc
        .create_composition(ehr, uv(&composition("every path"), "249", None))
        .await
        .expect("a composition commits")
        .version_uid();
    for path in [
        "uid/value",
        "contribution/id/value",
        "lifecycle_state/value",
        "lifecycle_state/defining_code/code_string",
        "lifecycle_state/defining_code/terminology_id/value",
        "commit_audit/time_committed",
        "commit_audit/time_committed/value",
        "commit_audit/system_id",
        "commit_audit/committer",
        "commit_audit/committer/name",
        "commit_audit/committer/external_ref/id/value",
        "commit_audit/committer/external_ref/namespace",
        "commit_audit/committer/external_ref/type",
        "commit_audit/change_type/value",
        "commit_audit/change_type/defining_code/code_string",
        "commit_audit/change_type/defining_code/terminology_id/value",
        "commit_audit/description",
        "commit_audit/description/value",
        "commit_audit/description/defining_code/code_string",
        "commit_audit/description/defining_code/terminology_id/value",
        "commit_audit/is_pending",
        "commit_audit/reason",
        "commit_audit/reason/value",
        "attestations",
        "attestations/reason/value",
    ] {
        let of = |class: &str| {
            format!("SELECT v/{path} FROM EHR e CONTAINS VERSION v{class} WHERE v/uid/value = $uid")
        };
        let named = json!({ "uid": uid });
        let bare = rows(&svc, &of(""), Some(ehr), named.clone()).await;
        assert_eq!(bare.len(), 1, "{path}: {bare:?}");
        assert_eq!(
            bare,
            rows(&svc, &of(" CONTAINS COMPOSITION c"), Some(ehr), named).await,
            "{path}"
        );
    }
}

/// AQL lists and counts the CONTRIBUTIONs of the EHRs, their versioned
/// COMPOSITIONs and the versions of those: the creation of the EHR is one
/// change set, and each commit after it is one more.
#[tokio::test]
async fn contributions_and_composition_versions_are_listed_and_counted() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&composition("first"), "249", None))
        .await
        .expect("the first composition commits");
    let second = svc
        .create_composition(ehr, uv(&composition("second"), "249", None))
        .await
        .expect("the second composition commits");
    let tip = second.version_uid();
    svc.update_composition(
        ehr,
        second.vo_id,
        uv(&composition("second"), "251", Some(&tip)),
    )
    .await
    .expect("the second composition is amended");
    let contributions = rows(
        &svc,
        "SELECT DISTINCT v/contribution/id/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]",
        None,
        json!({}),
    )
    .await;
    assert_eq!(contributions.len(), 4, "{contributions:?}");
    for (counted, expected) in [
        (
            "SELECT COUNT(DISTINCT v/contribution/id/value) \
             FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]",
            4,
        ),
        (
            "SELECT COUNT(v/uid/value) \
             FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
            3,
        ),
    ] {
        assert_eq!(
            rows(&svc, counted, None, json!({})).await,
            [json!([expected])],
            "{counted}"
        );
    }
    let versioned = rows(
        &svc,
        "SELECT COUNT(DISTINCT vo/uid/value) FROM EHR e \
         CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
        None,
        json!({}),
    )
    .await;
    assert_eq!(versioned[0][0].as_f64(), Some(2.0), "{versioned:?}");
}

/// The versions of a directory are found by the id of its versioned object,
/// oldest first, the one that deletes it last; the `FOLDER` a version holds
/// names that object.
#[tokio::test]
async fn the_versions_of_a_directory_are_listed_with_its_deletion() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let created = Box::pin(svc.create_directory(ehr, uv(&folder("root"), "249", None)))
        .await
        .expect("the directory is created")
        .version_uid();
    let renamed = uv(&folder("renamed"), "251", Some(&created));
    let updated = Box::pin(svc.update_directory(ehr, renamed))
        .await
        .expect("the directory is renamed")
        .version_uid();
    let current: ObjectVersionId = updated.parse().expect("a version uid");
    Box::pin(svc.delete_directory(ehr, deleting(Some(current))))
        .await
        .expect("the directory is deleted");
    let newest = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS FOLDER f \
         ORDER BY v/commit_audit/time_committed/value DESC LIMIT 1";
    let held = rows(&svc, newest, Some(ehr), json!({})).await;
    assert_eq!(held, [json!([updated])], "the deletion holds no FOLDER");
    let history = "SELECT v/uid/value, v/commit_audit/change_type/defining_code/code_string \
         FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] \
         WHERE vo/uid/value = $directory ORDER BY v/commit_audit/time_committed/value";
    let versions = rows(
        &svc,
        history,
        Some(ehr),
        json!({ "directory": vo_of(&created) }),
    )
    .await;
    assert_eq!(versions.len(), 3, "{versions:?}");
    assert_eq!(versions[0], json!([created, "249"]));
    assert_eq!(versions[1], json!([updated, "251"]));
    assert_eq!(versions[2][1], "523", "{versions:?}");
}
