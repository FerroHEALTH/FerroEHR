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

/// The value and the code of a node's name are read from its columns alone, and
/// each is what the name itself, rebuilt from the fragment, states: a plain
/// name, a coded one, one with a mapping and one with letters a JSON text
/// escapes, on a page and in an order (#8471).
#[tokio::test]
async fn a_cell_of_a_name_is_what_the_name_states() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let code = |code: &str| {
        serde_json::json!({
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "SNOMED-CT" },
            "code_string": code
        })
    };
    let names = [
        serde_json::json!({ "_type": "DV_TEXT", "value": "plain" }),
        serde_json::json!({ "_type": "DV_TEXT", "value": "naïve \"quoted\" \\ back, 中文" }),
        serde_json::json!({
            "_type": "DV_CODED_TEXT", "value": "coded", "defining_code": code("163020007")
        }),
        serde_json::json!({
            "_type": "DV_TEXT", "value": "mapped",
            "mappings": [{ "_type": "TERM_MAPPING", "match": "=", "target": code("75367002") }]
        }),
    ];
    for name in &names {
        let mut body = observation_composition("named", 120.0);
        body["content"][0]["name"] = name.clone();
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("the composition commits");
    }
    for order in ["", " ORDER BY c/context/start_time/value DESC LIMIT 10"] {
        let read = async |cells: &str| {
            let aql = format!(
                "SELECT {cells} FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o{order}"
            );
            let outcome = Box::pin(svc.execute_aql(&aql, None, &AqlQueryRequest::default()))
                .await
                .expect("the query runs");
            let rendered = outcome
                .result_set
                .to_value()
                .expect("the result set renders");
            rendered["rows"].as_array().expect("rows").clone()
        };
        let whole = read(
            "o/name, o/name/value, o/name/defining_code/code_string, \
             o/name/defining_code/terminology_id/value",
        )
        .await;
        assert_eq!(whole.len(), names.len(), "a row each{order}");
        for row in &whole {
            let name = &row[0];
            let stated = |path: &str| name.pointer(path).cloned().unwrap_or(Value::Null);
            assert_eq!(row[1], stated("/value"), "{name}{order}");
            assert_eq!(
                row[2],
                stated("/defining_code/code_string"),
                "{name}{order}"
            );
            assert_eq!(
                row[3],
                stated("/defining_code/terminology_id/value"),
                "{name}{order}"
            );
        }
        let mut alone: Vec<String> = read("o/name/value")
            .await
            .iter()
            .map(Value::to_string)
            .collect();
        let mut beside: Vec<String> = whole
            .iter()
            .map(|row| Value::Array(vec![row[1].clone()]).to_string())
            .collect();
        alone.sort();
        beside.sort();
        assert_eq!(
            alone, beside,
            "the same cells with no other beside them{order}"
        );
    }
}

/// A statement that selects a node's name selects neither the fragment nor the
/// columns that rebuild it (#8471).
#[test]
fn a_name_brings_no_fragment() {
    let of = |cells: &str| {
        crate::storage_plans::aql_sql_with(
            &format!("SELECT {cells} FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o"),
            &ferroehr::aql::ir::Params::default(),
            Vec::new(),
            Some(100),
        )
        .sql
    };
    let name = of("c/uid/value, o/name/value");
    assert!(!name.contains(r#""g0_0""#), "no group of columns:\n{name}");
    assert!(
        of("o/name").contains(r#""g0_0""#),
        "a whole name reads them"
    );
}
