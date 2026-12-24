// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `MIN` and `MAX` over a date/time compare instants and answer the value as
//! it is stored, its precision and its offset kept (#8247): the input type
//! "will also determine the return type" (QUERY master03 §MIN, §MAX), and a
//! reduced-precision value is a value of its own (RM `data_types` master07
//! §Partial Date/Times).

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};

use crate::fixtures::{create_ehr, observation_composition, uv};

/// The stored date/times, out of order. By their text the one at `+02:00` is
/// the latest; by their instant the last one is.
const STORED: [&str; 4] = [
    "2019",
    "2020-06-15T10:00:00+02:00",
    "1985-06",
    "2020-06-15T09:00:00Z",
];

/// The earliest and the latest instant of [`STORED`], as they are stored.
const EXTREMES: [&str; 2] = ["1985-06", "2020-06-15T09:00:00Z"];

/// Commits a composition per value of [`STORED`], which its context and its
/// event carry.
async fn seeded(svc: &FerroEhrService) -> EhrId {
    let ehr = create_ehr(svc).await;
    for (i, stored) in STORED.into_iter().enumerate() {
        let mut body = observation_composition(&format!("c {i}"), 1.0);
        let time = json!({ "_type": "DV_DATE_TIME", "value": stored });
        body["context"]["start_time"] = time.clone();
        body["context"]["end_time"] = time.clone();
        body["content"][0]["data"]["events"][0]["time"] = time;
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .unwrap_or_else(|e| panic!("create ({stored}): {e:?}"));
    }
    ehr
}

/// The one row `aql` answers.
async fn row(svc: &FerroEhrService, aql: &str) -> Value {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"][0]
        .clone()
}

#[tokio::test]
async fn the_extremes_of_a_date_time_are_answered_as_they_are_stored() {
    let (_db, svc) = crate::fixtures::service().await;
    seeded(&svc).await;
    for path in [
        "c/context/start_time/value",
        "c/context/end_time/value",
        "c/context/start_time",
        "o/data/events/time/value",
    ] {
        let from = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o";
        let together = row(&svc, &format!("SELECT MIN({path}), MAX({path}) {from}")).await;
        assert_eq!(together, json!(EXTREMES), "{path}");
        let alone = row(&svc, &format!("SELECT MAX({path}) {from}")).await;
        assert_eq!(alone, json!([EXTREMES[1]]), "{path}");
    }
}

#[tokio::test]
async fn the_extremes_of_a_text_read_over_several_nodes_share_one_walk() {
    let (_db, svc) = crate::fixtures::service().await;
    seeded(&svc).await;
    let path = "o/data/events/data/items/value/units";
    let answered = row(
        &svc,
        &format!(
            "SELECT MIN({path}), MAX({path}) \
             FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o"
        ),
    )
    .await;
    assert_eq!(answered, json!(["mm[Hg]", "mm[Hg]"]));
}

#[tokio::test]
async fn the_extremes_over_no_date_time_are_null() {
    let (_db, svc) = crate::fixtures::service().await;
    create_ehr(&svc).await;
    let path = "c/context/end_time/value";
    let answered = row(
        &svc,
        &format!("SELECT MIN({path}), MAX({path}) FROM EHR e CONTAINS COMPOSITION c"),
    )
    .await;
    assert_eq!(answered, json!([null, null]));
}
