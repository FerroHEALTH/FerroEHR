// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A copy arrives as its source holds it (RM common master06 §Copying).
//!
//! A commit refuses a second FOLDER hierarchy of one root, and a second live
//! persistent COMPOSITION of one template. An extract, a
//! whole-EHR import and a dump carry what another system committed, so they
//! are not judged by those rules and lose nothing.

use serde_json::{Value, json};
use sqlx::PgPool;

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;

use crate::admin_fixture::archive_dir;
use crate::fixtures::{composition, folder, seed_extract_ehr, service, uv};
use crate::whole_repository::WholeRepository as _;

/// How many live hierarchies `ehr` holds.
async fn hierarchies(pool: &PgPool, ehr: EhrId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.ehr_folder f \
         JOIN clinical.vo_head h ON h.vo_id = f.vo_id \
         WHERE f.ehr_id = $1 AND h.lifecycle_state <> '523'",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the live hierarchies")
}

/// How many live COMPOSITIONs `ehr` holds, each a [`list`]. An imported version
/// names its template in its body alone, so the head row is not asked for it.
async fn lists(pool: &PgPool, ehr: EhrId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.vo_head \
         WHERE ehr_id = $1 AND kind = 'COMPOSITION' AND lifecycle_state <> '523'",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the live lists")
}

const TEMPLATE: &str = "ferroehr.test.persistent_list";

/// An operational template of [`TEMPLATE`] that constrains the category alone.
fn template() -> String {
    let one = "<lower_included>true</lower_included><upper_included>true</upper_included>\
               <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
               <lower>1</lower><upper>1</upper>";
    let existence = format!("<existence>{one}</existence>");
    let occurrences = format!("<occurrences>{one}</occurrences>");
    let language = "<language><terminology_id><value>ISO_639-1</value></terminology_id>\
                    <code_string>en</code_string></language>";
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<template xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns="http://schemas.openehr.org/v1">
  {language}
  <description><original_author id="Original Author">a test</original_author><lifecycle_state>Initial</lifecycle_state><details>{language}<purpose>a persistent list</purpose></details></description>
  <uid><value>5a3e7c10-94b2-4d6f-8e21-c07d5b9f1a36</value></uid>
  <template_id><value>{TEMPLATE}</value></template_id>
  <concept>a persistent list</concept>
  <definition>
    <rm_type_name>COMPOSITION</rm_type_name>
    {occurrences}
    <node_id>at0000</node_id>
    <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>category</rm_attribute_name>{existence}<children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>DV_CODED_TEXT</rm_type_name>{occurrences}<node_id /><attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>defining_code</rm_attribute_name>{existence}<children xsi:type="C_CODE_PHRASE"><rm_type_name>CODE_PHRASE</rm_type_name>{occurrences}<node_id /><terminology_id><value>openehr</value></terminology_id><code_list>431</code_list></children></attributes></children></attributes>
    <archetype_id><value>openEHR-EHR-COMPOSITION.encounter.v1</value></archetype_id>
    <template_id><value>{TEMPLATE}</value></template_id>
    <term_definitions code="at0000"><items id="description">a list</items><items id="text">List</items></term_definitions>
  </definition>
</template>
"#
    )
}

/// A persistent COMPOSITION of [`TEMPLATE`].
fn list() -> Value {
    let mut list = composition("List");
    list["archetype_details"]["template_id"] = json!({ "_type": "TEMPLATE_ID", "value": TEMPLATE });
    list["category"]["value"] = json!("persistent");
    list["category"]["defining_code"]["code_string"] = json!("431");
    list
}

/// A service over a fresh database that holds [`TEMPLATE`].
async fn with_template() -> (testkit::TestDb, FerroEhrService) {
    let (db, svc) = service().await;
    svc.template_adl14_upload(&template())
        .await
        .expect("the template is uploaded");
    (db, svc)
}

/// The extract `whole` with its items of the class `kind` alone.
fn only(mut whole: Value, kind: &str) -> Extract {
    whole["chapters"][0]["items"]
        .as_array_mut()
        .expect("chapter items")
        .retain(|item| item["item"]["_type"] == json!(kind));
    openehr_its::json::from_canonical_value(&whole).expect("an EXTRACT")
}

/// Imports `ehr` of `svc` whole into one fresh store and loads a dump of `svc`
/// into another: the databases of the two.
async fn copied(svc: &FerroEhrService, ehr: EhrId) -> [testkit::TestDb; 2] {
    let whole = svc.export_ehr(ehr).await.expect("the whole export");
    let whole: Extract = openehr_its::json::from_canonical_value(&whole).expect("an EXTRACT");
    let (clone_db, clone) = with_template().await;
    clone
        .import_ehr(None, whole)
        .await
        .expect("a whole EHR is imported");

    let dir = archive_dir();
    let failed = svc
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("the dump");
    assert!(failed.is_empty(), "{failed:?}");
    let (loaded_db, loaded) = with_template().await;
    let failed = loaded.load_ehrs(dir.clone()).await.expect("the load");
    assert!(failed.is_empty(), "{failed:?}");
    let _ = std::fs::remove_dir_all(&dir);
    [clone_db, loaded_db]
}

#[tokio::test]
async fn a_second_hierarchy_of_one_root_arrives_by_extract_import_and_dump() {
    let (_source_db, source) = service().await;
    let (db, svc) = service().await;
    let (from, _) = seed_extract_ehr(&source).await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    svc.create_directory(ehr, uv(&folder("root"), "249", None))
        .await
        .expect("the directory");

    let whole = source.export_ehr(from).await.expect("the export");
    svc.import_ehr_extract(ehr, only(whole, "X_VERSIONED_FOLDER"))
        .await
        .expect("an extract adds a hierarchy of the same root");
    assert_eq!(hierarchies(&db.pool(), ehr).await, 2);
    for copy in copied(&svc, ehr).await {
        assert_eq!(hierarchies(&copy.pool(), ehr).await, 2);
    }
}

#[tokio::test]
async fn a_second_persistent_composition_arrives_by_extract_import_and_dump() {
    let (_source_db, source) = with_template().await;
    let (db, svc) = with_template().await;
    let from = crate::fixtures::create_ehr(&source).await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    for (svc, ehr) in [(&source, from), (&svc, ehr)] {
        svc.create_composition(ehr, uv(&list(), "249", None))
            .await
            .expect("the list");
    }

    let whole = source.export_ehr(from).await.expect("the export");
    svc.import_ehr_extract(ehr, only(whole, "X_VERSIONED_COMPOSITION"))
        .await
        .expect("an extract adds a list of the same template");
    assert_eq!(lists(&db.pool(), ehr).await, 2);
    for copy in copied(&svc, ehr).await {
        assert_eq!(lists(&copy.pool(), ehr).await, 2);
    }
}
