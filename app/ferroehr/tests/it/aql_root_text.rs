// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored text of a whole version is what its parsed value writes, byte
//! for byte, so an AQL cell that serves the text serves what the parsed body
//! served (#7574). Our own design; no openEHR spec governs the store.

use ferroehr::ids::VoId;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::storage::node_repo::SubtreeAnchor;
use serde_json::Value;
use sqlx::PgPool;

use crate::admin_fixture::repository;
use crate::fixtures::{composition, create_ehr, observation_composition, uv};

/// A file of the workspace, relative to this crate.
fn fixture(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// The root anchor of `vo`'s first version.
async fn root(pool: &PgPool, vo: VoId) -> SubtreeAnchor {
    let num_cap: i32 = sqlx::query_scalar(
        "SELECT num_cap FROM node WHERE vo_id = $1 AND sys_version = 1 AND num = 0",
    )
    .bind(vo.0)
    .fetch_one(pool)
    .await
    .expect("the root row");
    SubtreeAnchor {
        vo_id: vo,
        sys_version: 1,
        num: 0,
        num_cap,
    }
}

#[tokio::test]
async fn a_whole_version_reads_as_the_text_its_parsed_body_writes() {
    let (_db, pool, svc) = repository().await;
    svc.template_adl14_upload(&fixture(
        "../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt",
    ))
    .await
    .expect("upload the IPS template");
    let ips: Value = serde_json::from_str(&fixture(
        "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json",
    ))
    .expect("the IPS composition parses");
    let ehr = create_ehr(&svc).await;
    let mut anchors = Vec::new();
    for body in [
        ips,
        composition("naïve \"quoted\" \\ back\tslash, 中文, emoji 🩺, control \u{1}"),
    ] {
        let created = svc
            .create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("the composition commits");
        anchors.push(root(&pool, created.vo_id).await);
    }
    let texts = ferroehr::storage::node_repo::read_root_texts(&pool, &anchors)
        .await
        .expect("the texts read");
    let values = ferroehr::storage::node_repo::read_subtrees_canonical(&pool, &anchors)
        .await
        .expect("the bodies read");
    for anchor in &anchors {
        let written = serde_json::to_string(&values[anchor]).expect("the value writes");
        assert_eq!(texts[anchor], written, "anchor {anchor:?}");
    }
    let outcome = Box::pin(svc.execute_aql(
        "SELECT c FROM EHR e CONTAINS COMPOSITION c",
        None,
        &AqlQueryRequest::default(),
    ))
    .await
    .expect("the query runs");
    let rendered = outcome
        .result_set
        .to_value()
        .expect("the result set renders");
    let mut cells: Vec<String> = rendered["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| serde_json::to_string(&row[0]).expect("the cell writes"))
        .collect();
    let mut stored: Vec<String> = texts.into_values().collect();
    cells.sort();
    stored.sort();
    assert_eq!(cells, stored, "each AQL cell is its version's stored text");
}

/// A version several rows show is read once, and each of its cells holds the
/// whole text (#8471).
#[tokio::test]
async fn a_version_on_several_rows_is_whole_in_each() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut body = observation_composition("shown twice", 120.0);
    let mut entry = body["content"][0].clone();
    entry["name"]["value"] = Value::from("the second reading");
    body["content"]
        .as_array_mut()
        .expect("the content")
        .push(entry);
    let created = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("the composition commits");
    let anchor = root(&pool, created.vo_id).await;
    let texts = ferroehr::storage::node_repo::read_root_texts(&pool, &[anchor, anchor])
        .await
        .expect("the texts read");
    assert_eq!(texts.len(), 1, "one version is one text");
    let outcome = Box::pin(svc.execute_aql(
        "SELECT c, c FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o",
        None,
        &AqlQueryRequest::default(),
    ))
    .await
    .expect("the query runs");
    let rendered = outcome
        .result_set
        .to_value()
        .expect("the result set renders");
    let rows = rendered["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "a row for each OBSERVATION");
    for cell in rows.iter().flat_map(|row| row.as_array().expect("a row")) {
        assert_eq!(
            serde_json::to_string(cell).expect("the cell writes"),
            texts[&anchor],
            "every cell holds the whole version"
        );
    }
}
