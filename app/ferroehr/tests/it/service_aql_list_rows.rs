// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A list inside one entry answers a row per element (#8439), executed
//! against a real PostgreSQL 19 (shared testkit harness).
//!
//! QUERY master03 §Identified Paths does not say how many rows a path through
//! such a list answers, nor §WHERE which element a condition reads: the grain
//! is our own design (#8439), the one a list of structure nodes has. Paths
//! over one list read one element, two lists answer their product, and an
//! empty list answers one row with a `null` cell.

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, uv};

/// The list the cases read, of a surgeon (two identifiers), an anaesthetist
/// (one) and a nurse (none).
const P: &str = "c/context/participations";

fn participation(function: &str, name: &str, ids: &[&str]) -> Value {
    let mut performer = json!({ "_type": "PARTY_IDENTIFIED", "name": name });
    if !ids.is_empty() {
        performer["identifiers"] = ids
            .iter()
            .map(|id| json!({ "_type": "DV_IDENTIFIER", "id": id }))
            .collect();
    }
    json!({
        "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": function },
        "performer": performer
    })
}

fn link(target: &str) -> Value {
    json!({
        "_type": "LINK",
        "meaning": { "_type": "DV_TEXT", "value": "issue" },
        "type": { "_type": "DV_TEXT", "value": "clinical" },
        "target": { "_type": "DV_EHR_URI", "value": target }
    })
}

/// One composition with the three participations and two links, in one EHR.
async fn seeded() -> (testkit::TestDb, FerroEhrService, EhrId) {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let mut c = observation_composition("visit", 1.0);
    c["context"]["participations"] = json!([
        participation("surgeon", "Dr A", &["A1", "A2"]),
        participation("anaesthetist", "Dr B", &["B1"]),
        participation("nurse", "Dr C", &[]),
    ]);
    c["links"] = json!([link("ehr://x/1"), link("ehr://x/2")]);
    svc.create_composition(ehr, uv(&c, "249", None))
        .await
        .expect("the composition");
    (db, svc, ehr)
}

/// The rows of `SELECT {select} FROM … {tail}`, as answered.
async fn rows(svc: &FerroEhrService, ehr: &EhrId, select: &str, tail: &str) -> Vec<Value> {
    let aql = format!("SELECT {select} FROM EHR e CONTAINS COMPOSITION c {tail}");
    let request = AqlQueryRequest {
        ehr_ids: vec![*ehr],
        ..AqlQueryRequest::default()
    };
    let result = svc
        .execute_aql(&aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"));
    result.result_set.to_value().expect("a result set")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// [`rows`] in the order of their JSON text, for a query without `ORDER BY`.
async fn any_order(svc: &FerroEhrService, ehr: &EhrId, select: &str, tail: &str) -> Value {
    let mut found = rows(svc, ehr, select, tail).await;
    found.sort_by_key(Value::to_string);
    Value::from(found)
}

#[tokio::test]
async fn paths_over_one_list_read_one_element() {
    let (_db, svc, ehr) = seeded().await;
    let pair = format!("{P}/performer/name, {P}/function/value");
    assert_eq!(
        any_order(&svc, &ehr, &pair, "").await,
        json!([
            ["Dr A", "surgeon"],
            ["Dr B", "anaesthetist"],
            ["Dr C", "nurse"]
        ])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("{P}/function/value, {P}/function/value"),
            ""
        )
        .await,
        json!([
            ["anaesthetist", "anaesthetist"],
            ["nurse", "nurse"],
            ["surgeon", "surgeon"]
        ]),
        "one path used twice"
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("LENGTH({P}/function/value), {P}/function/value"),
            ""
        )
        .await,
        json!([[12, "anaesthetist"], [5, "nurse"], [7, "surgeon"]]),
        "a function argument"
    );
}

#[tokio::test]
async fn a_condition_and_a_cell_read_one_element() {
    let (_db, svc, ehr) = seeded().await;
    let name = format!("{P}/performer/name");
    for (condition, expected) in [
        (format!("{P}/function/value = 'surgeon'"), json!([["Dr A"]])),
        (
            format!("{P}/function/value != 'surgeon'"),
            json!([["Dr B"], ["Dr C"]]),
        ),
        (
            format!("NOT ({P}/function/value = 'surgeon')"),
            json!([["Dr B"], ["Dr C"]]),
        ),
        (
            format!("EXISTS {P}/performer/identifiers"),
            json!([["Dr A"], ["Dr B"]]),
        ),
        (
            format!("NOT EXISTS {P}/performer/identifiers"),
            json!([["Dr C"]]),
        ),
        (
            "c/links/target/value = 'ehr://x/2'".to_owned(),
            json!([["Dr A"], ["Dr B"], ["Dr C"]]),
        ),
    ] {
        assert_eq!(
            any_order(&svc, &ehr, &name, &format!("WHERE {condition}")).await,
            expected,
            "{condition}"
        );
    }
}

/// A condition over a list the SELECT does not read adds no row, and its tests
/// hold for one element together.
#[tokio::test]
async fn a_condition_over_an_unselected_list_adds_no_row() {
    let (_db, svc, ehr) = seeded().await;
    let both = |name: &str| {
        format!("WHERE {P}/function/value = 'surgeon' AND {P}/performer/name = '{name}'")
    };
    assert_eq!(
        any_order(&svc, &ehr, "c/name/value", &both("Dr A")).await,
        json!([["visit"]])
    );
    assert_eq!(
        any_order(&svc, &ehr, "c/name/value", &both("Dr B")).await,
        json!([]),
        "the surgeon is not Dr B"
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            "c/name/value",
            &format!("WHERE {P}/function/value != 'surgeon'")
        )
        .await,
        json!([["visit"]])
    );
    // No participation is a surgeon: a predicate on the step, under NOT EXISTS.
    for (function, expected) in [("surgeon", json!([])), ("midwife", json!([["visit"]]))] {
        assert_eq!(
            any_order(
                &svc,
                &ehr,
                "c/name/value",
                &format!("WHERE NOT EXISTS {P}[function/value = '{function}']")
            )
            .await,
            expected,
            "{function}"
        );
    }
}

#[tokio::test]
async fn two_lists_and_a_list_in_a_list() {
    let (_db, svc, ehr) = seeded().await;
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("{P}/performer/name, c/links/target/value"),
            &format!("WHERE {P}/function/value != 'nurse'")
        )
        .await,
        json!([
            ["Dr A", "ehr://x/1"],
            ["Dr A", "ehr://x/2"],
            ["Dr B", "ehr://x/1"],
            ["Dr B", "ehr://x/2"]
        ])
    );
    let nested = format!("{P}/performer/name, {P}/performer/identifiers/id");
    assert_eq!(
        any_order(&svc, &ehr, &nested, "").await,
        json!([
            ["Dr A", "A1"],
            ["Dr A", "A2"],
            ["Dr B", "B1"],
            ["Dr C", null]
        ])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &nested,
            &format!("WHERE {P}/performer/identifiers/id = 'A2'")
        )
        .await,
        json!([["Dr A", "A2"]])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!(
                "{P}[function/value = 'surgeon']/performer/name, \
                 {P}[function/value = 'nurse']/performer/name"
            ),
            ""
        )
        .await,
        json!([["Dr A", "Dr C"]]),
        "steps with other predicates are other lists"
    );
}

#[tokio::test]
async fn a_whole_element_is_a_cell() {
    let (_db, svc, ehr) = seeded().await;
    let found = rows(&svc, &ehr, P, &format!("WHERE {P}/performer/name = 'Dr C'")).await;
    assert_eq!(found, [json!([participation("nurse", "Dr C", &[])])]);
}

/// An aggregate counts the elements the condition keeps.
#[tokio::test]
async fn an_aggregate_reads_the_elements_the_condition_keeps() {
    let (_db, svc, ehr) = seeded().await;
    for (select, condition, expected) in [
        (format!("COUNT({P})"), String::new(), json!(3)),
        (
            format!("COUNT({P}/performer/identifiers)"),
            String::new(),
            json!(3),
        ),
        (
            format!("COUNT({P}/performer/name)"),
            format!("WHERE {P}/function/value = 'surgeon'"),
            json!(1),
        ),
        (
            format!("COUNT(DISTINCT {P}/performer/name)"),
            format!("WHERE {P}/function/value != 'surgeon'"),
            json!(2),
        ),
        (
            format!("MAX({P}/performer/name)"),
            format!("WHERE {P}/function/value != 'nurse'"),
            json!("Dr B"),
        ),
        (
            "COUNT(*)".to_owned(),
            format!("WHERE {P}/function/value != 'nurse'"),
            json!(1),
        ),
    ] {
        assert_eq!(
            rows(&svc, &ehr, &select, &condition).await,
            [json!([expected])],
            "{select} {condition}"
        );
    }
}

#[tokio::test]
async fn distinct_order_and_page_apply_to_the_rows() {
    let (_db, svc, ehr) = seeded().await;
    assert_eq!(
        rows(&svc, &ehr, "DISTINCT c/links/type/value", "").await,
        [json!(["clinical"])]
    );
    let name = format!("{P}/performer/name");
    let by_name = format!("ORDER BY {name} DESC");
    assert_eq!(
        rows(&svc, &ehr, &name, &by_name).await,
        [json!(["Dr C"]), json!(["Dr B"]), json!(["Dr A"])]
    );
    assert_eq!(
        rows(&svc, &ehr, &name, &format!("{by_name} LIMIT 1 OFFSET 1")).await,
        [json!(["Dr B"])]
    );
    assert_eq!(
        rows(&svc, &ehr, &format!("{P}/function/value"), &by_name).await,
        [
            json!(["nurse"]),
            json!(["anaesthetist"]),
            json!(["surgeon"])
        ],
        "the sort key is of the element the row shows"
    );
    assert_eq!(
        rows(&svc, &ehr, "c/name/value", &by_name).await,
        [json!(["visit"])],
        "a sort key over an unselected list adds no row"
    );
}

#[tokio::test]
async fn an_empty_list_is_one_row_with_an_empty_cell() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&observation_composition("bare", 1.0), "249", None))
        .await
        .expect("the composition");
    assert_eq!(
        rows(&svc, &ehr, "c/name/value, c/links/target/value", "").await,
        [json!(["bare", null])]
    );
    assert!(
        rows(
            &svc,
            &ehr,
            "c/name/value",
            "WHERE c/links/target/value != 'ehr://x/1'"
        )
        .await
        .is_empty(),
        "a condition on no element is unknown"
    );
}
