// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a `SELECT DISTINCT` of whole objects says it served, executed against a real
//! `PostgreSQL` (#8637).
//!
//! A row stands for every place that holds an equal object, so the access record
//! names the category and the origin of each of their versions (EHDS Annex II
//! 3.2(c) and (e)). Which object is equal to which is our own design, since QUERY
//! master03 §DISTINCT leaves it open.

use std::collections::BTreeSet;

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::{AqlQueryRequest, QueryOutcome};
use ferroehr::system_log::categories::{AccessedContent, ContentIds};
use serde_json::{Value, json};

use crate::admin_fixture::repository;
use crate::fixtures::{create_ehr, observation_composition, setup, uv};

/// The observations of every record.
const OBSERVATIONS: &str =
    "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o CONTAINS ELEMENT el";

/// The outcome of `aql` over the population.
async fn run(svc: &FerroEhrService, aql: &str) -> QueryOutcome {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
}

/// The rows of `outcome`.
fn rows(outcome: &QueryOutcome) -> Vec<Value> {
    outcome.result_set.to_value().expect("the rows render")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// Commits to `ehr` a composition of `archetype` that comes from `origin` and holds
/// the reading `magnitude`.
async fn commit(svc: &FerroEhrService, ehr: EhrId, archetype: &str, origin: &str, magnitude: f64) {
    let mut body = observation_composition("reading", magnitude);
    body["archetype_node_id"] = json!(archetype);
    body["archetype_details"]["archetype_id"]["value"] = json!(archetype);
    body["feeder_audit"] = json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": origin }
    });
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("{archetype}: {e:?}"));
}

/// The root archetypes of `served`.
fn archetypes(served: &[ContentIds]) -> BTreeSet<&str> {
    served
        .iter()
        .filter_map(|ids| ids.archetype_id.as_deref())
        .collect()
}

/// The root archetypes of the whole statement.
fn accessed(outcome: &QueryOutcome) -> BTreeSet<&str> {
    match &outcome.accessed {
        Some(AccessedContent::Objects(served)) => archetypes(served),
        other => panic!("the record names no object: {other:?}"),
    }
}

const ENCOUNTER: &str = "openEHR-EHR-COMPOSITION.encounter.v1";
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";

/// One row for an observation two records hold names both, whatever stands beside
/// it, and a page names the versions of its own rows alone.
#[tokio::test]
async fn a_folded_row_names_every_version_it_stands_for() {
    let (_db, svc, one) = setup().await;
    let other = create_ehr(&svc).await;
    commit(&svc, one, ENCOUNTER, "lab.example", 120.0).await;
    commit(&svc, other, REPORT, "ward.example", 120.0).await;
    commit(&svc, other, REPORT, "clinic.example", 140.0).await;

    for (cells, order) in [
        ("o", ""),
        ("o, el/value/magnitude", ""),
        ("o, el/value/magnitude", " ORDER BY el/value/magnitude"),
        ("o, el", ""),
    ] {
        let query = format!("SELECT DISTINCT {cells} {OBSERVATIONS}{order}");
        let outcome = run(&svc, &query).await;
        assert_eq!(rows(&outcome).len(), 2, "{query}");
        assert_eq!(
            outcome.served_origins,
            ["clinic.example", "lab.example", "ward.example"],
            "{query}"
        );
        assert_eq!(accessed(&outcome), BTreeSet::from([ENCOUNTER, REPORT]));
        for (ehr, archetype) in [(one, ENCOUNTER), (other, REPORT)] {
            assert_eq!(
                archetypes(&outcome.served_ehr_content[&ehr.to_string()]),
                BTreeSet::from([archetype]),
                "{query}: {ehr}"
            );
        }
    }

    for (direction, origins) in [
        ("ASC", vec!["lab.example", "ward.example"]),
        ("DESC", vec!["clinic.example"]),
    ] {
        let query = format!(
            "SELECT DISTINCT o, el/value/magnitude {OBSERVATIONS} \
             ORDER BY el/value/magnitude {direction} LIMIT 1"
        );
        let outcome = run(&svc, &query).await;
        assert_eq!(rows(&outcome).len(), 1, "{query}");
        assert_eq!(outcome.served_origins, origins, "{query}");
    }

    // The rows show the cells asked for and nothing the record alone reads.
    let outcome = run(&svc, &format!("SELECT DISTINCT o {OBSERVATIONS}")).await;
    for row in rows(&outcome) {
        assert_eq!(row.as_array().map(Vec::len), Some(1), "{row}");
        assert_eq!(row[0]["_type"], "OBSERVATION", "{row}");
    }
}

/// Beside the status of its record, which holds no data of any category, an
/// observation is still one of the objects served.
#[tokio::test]
async fn an_object_beside_the_status_of_its_record_is_named() {
    let (_db, svc, ehr) = setup().await;
    commit(&svc, ehr, ENCOUNTER, "lab.example", 120.0).await;
    commit(&svc, ehr, REPORT, "ward.example", 120.0).await;
    let outcome = run(
        &svc,
        &format!("SELECT DISTINCT e/ehr_status, o {OBSERVATIONS}"),
    )
    .await;
    assert_eq!(rows(&outcome).len(), 1);
    assert!(accessed(&outcome).is_superset(&BTreeSet::from([ENCOUNTER, REPORT])));
    for origin in ["lab.example", "ward.example"] {
        assert!(outcome.served_origins.iter().any(|named| named == origin));
    }
}

/// A plain value beside a whole object of another version is read from a version of
/// its own, which the record names as well (#8646).
#[tokio::test]
async fn a_value_beside_a_whole_object_names_its_own_version() {
    let (_db, svc, ehr) = setup().await;
    commit(&svc, ehr, ENCOUNTER, "lab.example", 120.0).await;
    commit(&svc, ehr, REPORT, "ward.example", 120.0).await;

    for order in ["", " ORDER BY el/value/magnitude"] {
        let query =
            format!("SELECT DISTINCT e/ehr_status, el/value/magnitude {OBSERVATIONS}{order}");
        let outcome = run(&svc, &query).await;
        assert_eq!(rows(&outcome).len(), 1, "{query}");
        assert_eq!(rows(&outcome)[0][1], json!(120.0), "{query}");
        assert!(
            accessed(&outcome).is_superset(&BTreeSet::from([ENCOUNTER, REPORT])),
            "{query}"
        );
        for origin in ["lab.example", "ward.example"] {
            assert!(
                outcome.served_origins.iter().any(|named| named == origin),
                "{query}: {origin}"
            );
        }
    }

    let query = format!(
        "SELECT DISTINCT c, d/name/value FROM EHR e \
         CONTAINS (COMPOSITION c[{ENCOUNTER}] AND COMPOSITION d[{REPORT}])"
    );
    let outcome = run(&svc, &query).await;
    assert_eq!(rows(&outcome).len(), 1);
    assert_eq!(accessed(&outcome), BTreeSet::from([ENCOUNTER, REPORT]));
    assert_eq!(outcome.served_origins, ["lab.example", "ward.example"]);
}

/// A page without an order is answered once it is full, and one that the first rows
/// do not fill reads on: no object is missed and none is on two pages.
#[tokio::test]
async fn a_page_without_an_order_reads_until_it_is_full() {
    let (_db, svc, ehr) = setup().await;
    for _ in 0..22 {
        commit(&svc, ehr, ENCOUNTER, "lab.example", 120.0).await;
    }
    commit(&svc, ehr, REPORT, "ward.example", 140.0).await;

    let page = |cells: &str, limit: u32, offset: u32| {
        format!("SELECT DISTINCT {cells} {OBSERVATIONS} LIMIT {limit} OFFSET {offset}")
    };
    for cells in [
        "o",
        "o, el/value/magnitude",
        "e/ehr_status, el/value/magnitude",
    ] {
        let whole = rows(&run(&svc, &format!("SELECT DISTINCT {cells} {OBSERVATIONS}")).await);
        assert_eq!(whole.len(), 2, "{cells}");
        for (limit, offset, expected) in [
            (1, 0, &whole[..1]),
            (1, 1, &whole[1..]),
            (2, 0, whole.as_slice()),
            (10, 0, whole.as_slice()),
            (2, 5, &whole[2..]),
        ] {
            let query = page(cells, limit, offset);
            assert_eq!(rows(&run(&svc, &query).await), expected, "{query}");
        }
    }

    // The record names what was read to answer: the first page met the second object nowhere.
    let first = run(&svc, &page("o", 1, 0)).await;
    assert_eq!(accessed(&first), BTreeSet::from([ENCOUNTER]));
    let second = run(&svc, &page("o", 1, 1)).await;
    assert_eq!(accessed(&second), BTreeSet::from([REPORT]));
    assert_eq!(second.served_origins, ["ward.example"]);
}

/// An archived record is neither counted nor named, whether it holds the same
/// object or another.
#[tokio::test]
async fn an_archived_object_is_in_no_folded_row() {
    let (_db, _pool, svc) = repository().await;
    let (kept, archived) = (create_ehr(&svc).await, create_ehr(&svc).await);
    commit(&svc, kept, ENCOUNTER, "lab.example", 120.0).await;
    commit(&svc, archived, REPORT, "ward.example", 120.0).await;
    commit(&svc, archived, REPORT, "ward.example", 140.0).await;
    svc.archive_ehrs(&[archived]).await.expect("archive");

    let outcome = run(&svc, &format!("SELECT DISTINCT o {OBSERVATIONS}")).await;
    assert_eq!(rows(&outcome).len(), 1);
    assert_eq!(outcome.served_origins, ["lab.example"]);
    assert_eq!(accessed(&outcome), BTreeSet::from([ENCOUNTER]));
    let counted = run(&svc, &format!("SELECT COUNT(DISTINCT o) {OBSERVATIONS}")).await;
    assert_eq!(rows(&counted), [json!([1])]);
}

/// A number is compared by its value however it is written, and a text by its
/// characters, where one looks like the other too.
#[tokio::test]
async fn a_number_is_compared_by_value_and_a_text_as_it_stands() {
    let (db, svc, ehr) = setup().await;
    for _ in 0..3 {
        commit(&svc, ehr, ENCOUNTER, "lab.example", 120.5).await;
    }
    // One reading each of 120.5, 120.500 and 120.
    let set = sqlx::query(
        "UPDATE node SET value_num = written.num FROM \
         (SELECT vo_id, (ARRAY[120.5, 120.500, 120.0])[row_number() OVER (ORDER BY vo_id)] AS num \
          FROM node WHERE tier = 'hot' AND value_type = 'DV_QUANTITY') AS written \
         WHERE node.tier = 'hot' AND node.vo_id = written.vo_id \
           AND node.value_type = 'DV_QUANTITY'",
    )
    .execute(&db.pool())
    .await
    .expect("the numbers are written");
    assert_eq!(set.rows_affected(), 3);
    for cell in ["o", "o/data", "o/data/events", "el"] {
        let counted = run(
            &svc,
            &format!("SELECT COUNT(DISTINCT {cell}) {OBSERVATIONS}"),
        )
        .await;
        assert_eq!(rows(&counted), [json!([2])], "{cell}");
        let kept = run(&svc, &format!("SELECT DISTINCT {cell} {OBSERVATIONS}")).await;
        assert_eq!(rows(&kept).len(), 2, "{cell}");
    }

    let texts = ["v1.0, x", "v1, x", "v1.50] \\\"2.0, y", "v1.5] \\\"2, y"];
    for text in texts {
        let mut body = observation_composition("note", 1.0);
        body["content"][0]["archetype_node_id"] = json!("openEHR-EHR-OBSERVATION.note.v1");
        body["content"][0]["archetype_details"]["archetype_id"]["value"] =
            json!("openEHR-EHR-OBSERVATION.note.v1");
        body["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] =
            json!({ "_type": "DV_TEXT", "value": text });
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("the note commits");
    }
    let notes = "FROM EHR e CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.note.v1]";
    for cell in ["o", "o/data"] {
        let counted = run(&svc, &format!("SELECT COUNT(DISTINCT {cell}) {notes}")).await;
        assert_eq!(rows(&counted), [json!([texts.len()])], "{cell}");
    }
}
