// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An aggregate with an `ORDER BY` on a path answers its one row (#8434),
//! executed against a real PostgreSQL 19 (shared testkit harness).
//!
//! QUERY master03 §ORDER BY "is used to sort the returned results" and takes
//! any identified path; §Aggregate functions calculate "a single result
//! value", and AQL 1.1 defines no grouping. The result is one row, which every
//! order leaves as it is.

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::version_update::WriteRequest;
use serde_json::{Value, json};

use crate::fixtures::{create_ehr, observation_composition, uv};
use crate::typed_body::typed;

/// Every aggregate function, over a number at `number` and a text at `text`.
fn aggregates(object: &str, number: &str, text: &str) -> String {
    format!(
        "COUNT(*), COUNT({object}), COUNT(DISTINCT {text}), MIN({text}), MAX({text}), \
         MIN({number}), MAX({number}), SUM({number}), AVG({number})"
    )
}

/// The rows of `aql`.
async fn rows(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("a rows array")
        .clone()
}

/// Holds `row` to the aggregates of the names `a`, `b`, `b` and the numbers
/// 80, 20 and 50.
fn assert_aggregates(row: &Value, aql: &str) {
    for (i, want) in [json!(3), json!(3), json!(2), json!("a"), json!("b")]
        .iter()
        .enumerate()
    {
        assert_eq!(&row[i], want, "column {i} of {aql}: {row}");
    }
    for (i, want) in [(5, 20.0), (6, 80.0), (7, 150.0), (8, 50.0)] {
        assert_eq!(row[i].as_f64(), Some(want), "column {i} of {aql}: {row}");
    }
}

/// Runs `select` over `from` under each of `orders`, alone and with a
/// `LIMIT`, and holds the one row to [`assert_aggregates`]; an `OFFSET` past
/// that row leaves none (QUERY master03 §LIMIT).
async fn assert_ordered(svc: &FerroEhrService, select: &str, from: &str, orders: &[&str]) {
    for order in orders {
        let ordered = format!("SELECT {select} {from} ORDER BY {order}");
        for aql in [
            ordered.clone(),
            format!("{ordered} LIMIT 1"),
            format!("{ordered} LIMIT 10 OFFSET 0"),
            ordered.replacen("SELECT", "SELECT DISTINCT", 1),
        ] {
            let answered = rows(svc, &aql).await;
            assert_eq!(answered.len(), 1, "one row for {aql}: {answered:?}");
            assert_aggregates(&answered[0], &aql);
        }
        let past = format!("{ordered} LIMIT 1 OFFSET 1");
        assert!(rows(svc, &past).await.is_empty(), "no row for {past}");
        for column in select.split(", ") {
            let alone = format!("SELECT {column} {from} ORDER BY {order}");
            assert_eq!(rows(svc, &alone).await.len(), 1, "one row for {alone}");
        }
    }
}

async fn clinical() -> (testkit::TestDb, FerroEhrService) {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    for (name, magnitude) in [("a", 80.0), ("b", 20.0), ("b", 50.0)] {
        let body = observation_composition(name, magnitude);
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .unwrap_or_else(|e| panic!("create_composition: {e:?}"));
    }
    (db, svc)
}

const CLINICAL: &str = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o";
const MAGNITUDE: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";

#[tokio::test]
async fn an_aggregate_over_ehrs_answers_its_row_under_any_order() {
    let (_db, svc) = Box::pin(clinical()).await;
    assert_ordered(
        &svc,
        &aggregates("c", MAGNITUDE, "c/name/value"),
        CLINICAL,
        &[
            "c/name/value",
            "c/context/start_time/value DESC",
            "e/ehr_id/value",
            &format!("{MAGNITUDE} DESC, c/name/value ASC"),
        ],
    )
    .await;
}

/// A person named `name` with one quantity of `magnitude` in its details.
fn person(name: &str, magnitude: f64) -> Value {
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let element = |code: &str, value: Value| {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": code,
            "name": text("item"),
            "value": value,
        })
    };
    let tree = |code: &str, item: Value| {
        json!({
            "_type": "ITEM_TREE",
            "archetype_node_id": code,
            "name": text("tree"),
            "items": [item],
        })
    };
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": {
                "_type": "ARCHETYPE_ID",
                "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
            },
            "rm_version": "1.1.0",
        },
        "name": text(name),
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0003",
            "name": text("legal name"),
            "details": tree("at0004", element("at0005", text(name))),
        }],
        "details": tree("at0001", element("at0002", json!({
            "_type": "DV_QUANTITY",
            "magnitude": magnitude,
            "units": "kg",
        }))),
    })
}

#[tokio::test]
async fn an_aggregate_over_persons_answers_its_row_under_any_order() {
    let (_db, svc) = crate::fixtures::service().await;
    for (name, magnitude) in [("a", 80.0), ("b", 20.0), ("b", 50.0)] {
        svc.party_create(
            PartyKind::Person,
            WriteRequest::new(typed(&person(name, magnitude))),
        )
        .await
        .unwrap_or_else(|e| panic!("create a person: {e:?}"));
    }
    let number = "p/details[at0001]/items[at0002]/value/magnitude";
    assert_ordered(
        &svc,
        &aggregates("p", number, "p/name/value"),
        "FROM PERSON p",
        &[
            "p/name/value",
            "p/uid/value DESC",
            &format!("{number} DESC, p/name/value"),
        ],
    )
    .await;
}

/// A sorting expression is an identified path (QUERY master03 §ORDER BY), so
/// an aggregate's alias names no variable, and a plain column beside an
/// aggregate has no grouping: each stays the caller's `400`.
#[tokio::test]
async fn an_alias_key_and_a_mixed_projection_stay_refused() {
    let (_db, svc) = crate::fixtures::service().await;
    for aql in [
        format!("SELECT COUNT(c) AS total {CLINICAL} ORDER BY total"),
        "SELECT COUNT(p) AS total FROM PERSON p ORDER BY total DESC LIMIT 1".to_owned(),
        format!("SELECT c/name/value, COUNT(c) {CLINICAL} ORDER BY c/name/value"),
        "SELECT p/name/value, COUNT(p) FROM PERSON p ORDER BY p/name/value".to_owned(),
    ] {
        let refused = svc
            .execute_aql(&aql, None, &AqlQueryRequest::default())
            .await
            .expect_err("refused");
        assert!(
            matches!(refused, ServiceError::BadRequest(_)),
            "a typed 400 for {aql}, got {refused:?}"
        );
    }
}
