// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The condition the viewer's query builder writes on a value that can be a
//! bound, such as "> 300", against a real PostgreSQL (#8250).
//!
//! RM 1.2.0 `DV_QUANTIFIED.magnitude_status` says on which side of the
//! magnitude the value lies, and `less_than` compares the magnitudes alone.
//! QUERY 1.1 does not speak of a bound, so a query that has to find one tests
//! the status beside the number, on the same node.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, uv};

/// The value of the minimal observation, from its variable `o`.
const AT: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";

/// The stored values: every status of 300, each under its own name.
const STORED: [(&str, Option<&str>); 7] = [
    ("300", None),
    ("= 300", Some("=")),
    ("< 300", Some("<")),
    ("<= 300", Some("<=")),
    ("> 300", Some(">")),
    (">= 300", Some(">=")),
    ("~ 300", Some("~")),
];

/// A quantity of `magnitude` with `status`.
fn quantity(magnitude: f64, status: Option<&str>) -> Value {
    let mut value = json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mg/L" });
    if let Some(status) = status {
        value["magnitude_status"] = json!(status);
    }
    value
}

/// Stores a composition named `name` with one event per value of `values`.
async fn store(svc: &FerroEhrService, ehr: &EhrId, name: &str, values: Vec<Value>) {
    let mut composition = observation_composition(name, 0.0);
    let events = &mut composition["content"][0]["data"]["events"];
    let event = events[0].clone();
    *events = values
        .into_iter()
        .map(|value| {
            let mut event = event.clone();
            event["data"]["items"][0]["value"] = value;
            event
        })
        .collect();
    svc.create_composition(*ehr, uv(&composition, "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition: {e:?}"));
}

/// The first column of the rows `aql` answers, as text.
async fn column(svc: &FerroEhrService, ehr: &EhrId, aql: &str) -> Vec<String> {
    let request = AqlQueryRequest {
        ehr_ids: vec![*ehr],
        ..AqlQueryRequest::default()
    };
    let answer = svc
        .execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("a result set");
    answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            row[0]
                .as_str()
                .map_or_else(|| row[0].to_string(), str::to_owned)
        })
        .collect()
}

/// The condition the builder writes for `op` against `limit`.
fn may_hold(op: &str, limit: u16) -> String {
    let plain = format!("{AT}/magnitude {op} {limit}");
    let above = format!("{AT}/magnitude_status matches {{'>', '>='}}");
    let below = format!("{AT}/magnitude_status matches {{'<', '<='}}");
    match op {
        ">" | ">=" => format!("({plain} OR {above})"),
        "<" | "<=" => format!("({plain} OR {below})"),
        "!=" => format!("({plain} OR {AT}/magnitude_status matches {{'<', '<=', '>', '>='}})"),
        _ => format!(
            "({plain} OR ({above} AND {AT}/magnitude < {limit}) OR ({below} AND {AT}/magnitude > {limit}))"
        ),
    }
}

#[tokio::test]
async fn a_condition_finds_each_bound_for_which_it_may_hold() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    for (name, status) in STORED {
        store(&svc, &ehr, name, vec![quantity(300.0, status)]).await;
    }
    let every: BTreeSet<&str> = STORED.iter().map(|(name, _)| *name).collect();
    let above = BTreeSet::from(["> 300", ">= 300"]);
    let below = BTreeSet::from(["< 300", "<= 300"]);
    let bounds: BTreeSet<&str> = above.union(&below).copied().collect();
    let cases = [
        (">=", 250, &every),
        (">=", 350, &above),
        (">", 350, &above),
        ("<=", 350, &every),
        ("<=", 250, &below),
        ("<", 250, &below),
        ("=", 250, &below),
        ("=", 350, &above),
        ("=", 300, &every),
        ("!=", 300, &bounds),
        ("!=", 250, &every),
    ];
    for (op, limit, expected) in cases {
        let aql = format!(
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.minimal.v1] WHERE {}",
            may_hold(op, limit)
        );
        let found = column(&svc, &ehr, &aql).await;
        let found: BTreeSet<&str> = found.iter().map(String::as_str).collect();
        assert_eq!(expected, &found, "{op} {limit}");
    }
}

/// The bound of one event says nothing of another event of the same entry.
#[tokio::test]
async fn a_bound_is_read_with_the_number_of_its_own_event() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let values = vec![quantity(300.0, Some(">")), quantity(120.0, None)];
    store(&svc, &ehr, "two events", values).await;
    let aql = |condition: &str| {
        format!(
            "SELECT {AT}/magnitude FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.minimal.v1] WHERE {condition}"
        )
    };
    let number = |rows: Vec<String>| -> Vec<f64> {
        rows.iter()
            .map(|row| row.parse().expect("a magnitude"))
            .collect()
    };
    let high = number(column(&svc, &ehr, &aql(&may_hold(">=", 350))).await);
    assert_eq!(high, [300.0], "the plain 120 is no value of 350 or more");
    let low = number(column(&svc, &ehr, &aql(&may_hold("<=", 200))).await);
    assert_eq!(low, [120.0], "a value above 300 is none of 200 or less");
}
