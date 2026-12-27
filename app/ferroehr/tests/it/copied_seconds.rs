// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A copy arrives as its source holds it (RM common master06 §Copying).
//!
//! A commit refuses a second FOLDER hierarchy of one root. An extract, a
//! whole-EHR import and a dump carry what another system committed, so they
//! are not judged by that rule and lose nothing.

use serde_json::{Value, json};
use sqlx::PgPool;

use ferroehr::ids::EhrId;
use ferroehr::service::admin::types::ExportSpec;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;

use crate::admin_fixture::archive_dir;
use crate::fixtures::{folder, seed_extract_ehr, service, uv};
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

/// The extract `whole` with its FOLDER items alone.
fn folders_of(mut whole: Value) -> Extract {
    whole["chapters"][0]["items"]
        .as_array_mut()
        .expect("chapter items")
        .retain(|item| item["item"]["_type"] == json!("X_VERSIONED_FOLDER"));
    openehr_its::json::from_canonical_value(&whole).expect("an EXTRACT")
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

    let extract = folders_of(source.export_ehr(from).await.expect("the export"));
    svc.import_ehr_extract(ehr, extract)
        .await
        .expect("an extract adds a hierarchy of the same root");
    assert_eq!(hierarchies(&db.pool(), ehr).await, 2);

    let whole = svc.export_ehr(ehr).await.expect("the whole export");
    let whole: Extract = openehr_its::json::from_canonical_value(&whole).expect("an EXTRACT");
    let (clone_db, clone) = service().await;
    clone
        .import_ehr(None, whole)
        .await
        .expect("a whole EHR is imported");
    assert_eq!(hierarchies(&clone_db.pool(), ehr).await, 2);

    let dir = archive_dir();
    let failed = svc
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("the dump");
    assert!(failed.is_empty(), "{failed:?}");
    let (loaded_db, loaded) = service().await;
    let failed = loaded.load_ehrs(dir.clone()).await.expect("the load");
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(hierarchies(&loaded_db.pool(), ehr).await, 2);
    let _ = std::fs::remove_dir_all(&dir);
}
