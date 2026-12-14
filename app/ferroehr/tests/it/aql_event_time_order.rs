// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An `ORDER BY` on the time of an event sorts by `node.event_time`, which
//! the writer fills with `ext.openehr_timestamp` of the same text a JSON read
//! of the leaf coerces, and answers the rows the JSON read answers, in the
//! same order (#7553).
//!
//! QUERY master03 §ORDER BY sorts a date/time leaf as a date/time quantity;
//! the events below carry offsets and fractional seconds, so a text order
//! and the instant order differ. No openEHR spec governs the column: our own
//! design.

use serde_json::Value;

use ferroehr::aql::ir::Params;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{ckm_example, uv};
use crate::storage_plans::aql_sql_with;

/// The event times of the store's compositions, one each, as committed:
/// none shares an instant with another, and their text order is not their
/// instant order.
const TIMES: [&str; 6] = [
    "2026-03-01T10:00:00Z",
    "2026-03-01T13:30:00+02:00",
    "2026-03-01T09:15:00.250Z",
    "2026-03-01T08:00:00-05:00",
    "2026-03-02T00:00:00Z",
    "2026-02-28T23:59:59.999Z",
];

/// The event times above newest first, as their instants order them.
const NEWEST_FIRST: [&str; 6] = [
    "2026-03-02T00:00:00Z",
    "2026-03-01T08:00:00-05:00",
    "2026-03-01T13:30:00+02:00",
    "2026-03-01T10:00:00Z",
    "2026-03-01T09:15:00.250Z",
    "2026-02-28T23:59:59.999Z",
];

/// The blood pressure readings of one EHR, newest first, each read as
/// `time` reads it: `/value` through the column, the object through JSON.
fn readings(time: &str) -> String {
    format!(
        "SELECT o/data[at0001]/events[at0006]/time/value, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude \
         FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
         ORDER BY o/data[at0001]/events[at0006]/{time} DESC"
    )
}

/// `body` with the time of every event set to `time`.
fn timed(body: &Value, time: &str) -> Value {
    fn walk(node: &mut Value, time: &str) {
        match node {
            Value::Object(map) => {
                if matches!(
                    map.get("_type").and_then(Value::as_str),
                    Some("POINT_EVENT" | "INTERVAL_EVENT")
                ) && let Some(at) = map.get_mut("time")
                {
                    at["value"] = Value::String(time.to_owned());
                }
                map.values_mut().for_each(|child| walk(child, time));
            }
            Value::Array(items) => items.iter_mut().for_each(|child| walk(child, time)),
            _ => {}
        }
    }
    let mut body = body.clone();
    walk(&mut body, time);
    body
}

/// An EHR of one vital-signs composition for each of [`TIMES`].
async fn seeded(svc: &FerroEhrService) -> EhrId {
    let body = ckm_example(svc, "vital-signs").await;
    let ehr = crate::fixtures::create_ehr(svc).await;
    for time in TIMES {
        svc.create_composition(ehr, uv(&timed(&body, time), "249", None))
            .await
            .expect("commit a timed composition");
    }
    ehr
}

/// The rows `aql` answers over `ehr`.
async fn rows(svc: &FerroEhrService, aql: &str, ehr: EhrId) -> Vec<Value> {
    let request = AqlQueryRequest {
        fetch: Some(50),
        parameters: [("ehr_uid".to_owned(), Value::String(ehr.0.to_string()))].into(),
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set serializes")["rows"]
        .as_array()
        .cloned()
        .expect("a rows array")
}

/// A sort on `time/value` reads `node.event_time` and answers the rows a
/// sort on the `time` object, read from JSON, answers, newest instant first.
#[tokio::test]
async fn a_sort_on_an_event_time_reads_its_column_and_keeps_the_order() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = seeded(&svc).await;
    let column = readings("time/value");
    let json = readings("time");
    let by_column = rows(&svc, &column, ehr).await;
    let by_json = rows(&svc, &json, ehr).await;
    let times: Vec<&str> = by_column.iter().filter_map(|row| row[0].as_str()).collect();
    assert_eq!(times, NEWEST_FIRST, "the instants order the rows");
    assert_eq!(
        by_column, by_json,
        "the column orders as the JSON read does"
    );
    let params = Params::default().with(
        "ehr_uid",
        ferroehr::aql::ir::ParamValue::Str(ehr.0.to_string()),
    );
    let sorted_by = |aql: &str| {
        crate::served_q::query_text(&aql_sql_with(aql, &params, Vec::new(), Some(50)).sql)
            .contains(r#"."event_time" AS "ord_k_0""#)
    };
    assert!(sorted_by(&column), "a sort on time/value reads the column");
    assert!(
        !sorted_by(&json),
        "a sort on the time object reads the JSON"
    );
}
