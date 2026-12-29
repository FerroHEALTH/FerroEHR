// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scalar functions, `LIKE` and `SELECT DISTINCT ... ORDER BY` on the
//! values that once ended in a `500` or in no word (#8491, #8493, #8496),
//! executed against a real PostgreSQL (shared testkit harness).

use serde_json::{Value, json};

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{observation_composition, queried, setup, uv};
use crate::service_aql_value_edges::of_a_template;

const FROM: &str = "FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS OBSERVATION o";
/// The whole value of the one ELEMENT.
const ITEM: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";

/// Commits a composition named `name` that started at `start` and holds
/// `value` at [`ITEM`].
async fn commit(svc: &FerroEhrService, ehr: EhrId, name: &str, start: &str, value: Value) {
    let mut body = observation_composition(name, 0.0);
    body["context"]["start_time"] = json!({ "_type": "DV_DATE_TIME", "value": start });
    body["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] = value;
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("{name} commits: {e:?}"));
}

/// A `DV_QUANTITY` of `magnitude`.
fn quantity(magnitude: f64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mm[Hg]" })
}

/// The names of the compositions `condition` keeps, sorted.
async fn kept(svc: &FerroEhrService, ehr: EhrId, condition: &str) -> Vec<Value> {
    let aql = format!("SELECT c/name/value {FROM} WHERE {condition} ORDER BY c/name/value");
    let rows = queried(svc, ehr, &aql).await;
    rows.into_iter().map(|row| row[0].clone()).collect()
}

/// An argument no result is defined for gives no value, one past a bound the
/// bound, and the other rows answer (#8496).
#[tokio::test]
async fn a_function_without_a_result_gives_no_value() {
    let (_db, svc, ehr) = setup().await;
    commit(&svc, ehr, "BP", "2019-03-01T10:00:00Z", quantity(81.5)).await;
    let rows = queried(
        &svc,
        ehr,
        &format!(
            "SELECT MOD({ITEM}/magnitude, 0), SUBSTRING(c/name/value, 1, -1), \
             SUBSTRING(c/name/value, 2, 99999999999), ROUND({ITEM}/magnitude, -99999999999), \
             CONCAT('n', LENGTH(c/name/value)), CEIL(LENGTH(c/name/value)) {FROM}"
        ),
    )
    .await;
    assert_eq!(rows, [json!([null, null, "P", 0, "n2", 2])]);
    // A position starts at 1, and a position, a length and a number of decimals are Integers
    // (QUERY master03 §SUBSTRING, §ROUND).
    let rows = queried(
        &svc,
        ehr,
        &format!(
            "SELECT SUBSTRING(c/name/value, 0), SUBSTRING(c/name/value, -1, 2), \
             SUBSTRING(c/name/value, 1.5), SUBSTRING(c/name/value, 1, 0.5), \
             ROUND({ITEM}/magnitude, 0.5), SUBSTRING(c/name/value, 2.0, 1) {FROM}"
        ),
    )
    .await;
    assert_eq!(rows, [json!([null, null, null, null, null, "P"])]);
}

/// A function compares as a literal of the value it gives does, on either
/// side (#8496, QUERY master03 §Identified expression).
#[tokio::test]
async fn a_function_compares_by_the_kind_it_gives() {
    let (_db, svc, ehr) = setup().await;
    commit(&svc, ehr, "BP", "2019-03-01T10:00:00Z", quantity(81.5)).await;
    let magnitude = format!("{ITEM}/magnitude");
    let row = [json!("BP")];
    for (condition, holds) in [
        ("LENGTH(c/name/value) = 2".to_owned(), true),
        ("LENGTH(c/name/value) = '2'".to_owned(), true),
        ("CONCAT(c/name/value, 'x') = 5".to_owned(), false),
        ("CONCAT(c/name/value, 'x') = 'BPx'".to_owned(), true),
        ("CONTAINS(c/name/value, 'B') = true".to_owned(), true),
        (format!("MOD({magnitude}, 0) = 1"), false),
        (format!("MOD({magnitude}, 2) = 1.5"), true),
        (format!("{magnitude} > LENGTH(c/name/value)"), true),
        (
            "SUBSTRING(c/context/start_time/value, 1, 7) <= c/context/start_time/value".to_owned(),
            true,
        ),
        (
            "c/context/start_time/value < SUBSTRING(c/context/start_time/value, 1, 7)".to_owned(),
            false,
        ),
        (
            "c/context/start_time/value < CURRENT_DATE()".to_owned(),
            true,
        ),
        (
            "v/commit_audit/time_committed/value \
             >= SUBSTRING(v/commit_audit/time_committed/value, 1, 4)"
                .to_owned(),
            true,
        ),
        (format!("ROUND({magnitude}, 99999999999) = 81.5"), true),
    ] {
        let want = if holds { &row[..] } else { &[] };
        assert_eq!(kept(&svc, ehr, &condition).await, want, "{condition}");
    }
}

/// `CURRENT_TIME()` opposite a `DV_TIME` reads as a time (#8496, QUERY
/// master03 §`CURRENT_TIME`).
#[tokio::test]
async fn current_time_compares_with_a_time() {
    let (_db, svc, ehr) = setup().await;
    let midnight = json!({ "_type": "DV_TIME", "value": "00:00:00" });
    let mut body = observation_composition("t", 1.0);
    body["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] = midnight;
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("the time commits");
    for (condition, holds) in [
        (format!("{ITEM} <= CURRENT_TIME()"), true),
        (format!("{ITEM}/value <= CURRENT_TIME()"), true),
        (format!("CURRENT_TIME() < {ITEM}"), false),
        ("LENGTH(CURRENT_TIME()) = 8".to_owned(), true),
        // A time names no day, so it is read as its literal is, before every date.
        (
            "c/context/start_time/value > CURRENT_TIME()".to_owned(),
            true,
        ),
    ] {
        let want: &[Value] = if holds { &[json!("t")] } else { &[] };
        assert_eq!(kept(&svc, ehr, &condition).await, want, "{condition}");
    }
}

/// A value of the query no function takes is the caller's `400` (#8496).
#[tokio::test]
async fn a_value_no_function_takes_is_a_bad_request() {
    let (_db, svc, ehr) = setup().await;
    commit(&svc, ehr, "BP", "2019-03-01T10:00:00Z", quantity(81.5)).await;
    for condition in [
        "LENGTH(c/name/value) = 'two'",
        "LENGTH(c/name/value) = true",
        "CONTAINS(c/name/value, 'B') = 1",
        "ABS('x') = 1",
        "ABS('1e999999') = 1",
        "ABS(c/name/value) = 1",
        "v/commit_audit/committer = 'x'",
    ] {
        let aql = format!("SELECT c/name/value {FROM} WHERE {condition}");
        let request = AqlQueryRequest {
            ehr_ids: vec![ehr],
            ..AqlQueryRequest::default()
        };
        let refused = svc.execute_aql(&aql, None, &request).await;
        assert!(
            matches!(refused, Err(ServiceError::BadRequest(_))),
            "{condition}: {:?}",
            refused.err()
        );
    }
}

/// `LIKE` and the string functions read the ISO 8601 text of a date/time,
/// whole or by its `value`, and the text the result set writes for a time the
/// server recorded (#8493, QUERY master03 §LIKE, whose own example is the
/// first condition).
#[tokio::test]
async fn like_reads_the_text_of_a_date_time() {
    let (_db, svc, ehr) = setup().await;
    let date = json!({ "_type": "DV_DATE", "value": "2019-04" });
    commit(&svc, ehr, "BP", "2019-03-01T10:00:00Z", date).await;
    for (condition, holds) in [
        ("c/context/start_time LIKE '2019-0?-*'".to_owned(), true),
        (
            "c/context/start_time/value LIKE '2019-0?-*'".to_owned(),
            true,
        ),
        (
            "c/context/start_time LIKE '*DV_DATE_TIME*'".to_owned(),
            false,
        ),
        (format!("{ITEM} LIKE '2019-0?'"), true),
        (format!("{ITEM}/value LIKE '2019-0?'"), true),
        ("e/time_created/value LIKE '20??-*T*'".to_owned(), true),
        ("e/time_created LIKE '1999*'".to_owned(), false),
        (
            "v/commit_audit/time_committed/value LIKE '20??-*T*'".to_owned(),
            true,
        ),
        ("v/commit_audit/is_pending LIKE 't*'".to_owned(), false),
        ("LENGTH(c/context/start_time) = 20".to_owned(), true),
    ] {
        let want: &[Value] = if holds { &[json!("BP")] } else { &[] };
        assert_eq!(kept(&svc, ehr, &condition).await, want, "{condition}");
    }
    let rows = queried(
        &svc,
        ehr,
        &format!(
            "SELECT v/commit_audit/time_committed/value, \
             CONCAT(v/commit_audit/time_committed/value, ''), e/time_created/value, \
             SUBSTRING(e/time_created/value, 1) {FROM}"
        ),
    )
    .await;
    assert_eq!(rows[0][0], rows[0][1], "time_committed");
    assert_eq!(rows[0][2], rows[0][3], "time_created");
}

/// `SELECT DISTINCT` with `ORDER BY` gives the order the query has without
/// it, and drops the same duplicates as without the order (#8491).
#[tokio::test]
async fn a_distinct_keeps_the_order_of_the_values() {
    let (_db, svc, ehr) = setup().await;
    let mut precise = quantity(5.0);
    precise["precision"] = json!(1);
    let proportion =
        json!({ "_type": "DV_PROPORTION", "numerator": 9.0, "denominator": 3.0, "type": 0 });
    for (name, start, value) in [
        ("a", "2026-06-01T10:00:00+02:00", precise),
        ("b", "2026-06-01T09:00:00Z", quantity(40.0)),
        ("c", "2026-06-01T09:30:00Z", proportion),
        ("d", "2026-06-01T09:30:00Z", quantity(40.0)),
    ] {
        commit(&svc, ehr, name, start, value).await;
    }
    let time = "c/context/start_time/value";
    for direction in ["", " DESC"] {
        for path in [time, "c/context/start_time", ITEM, "e/ehr_id/value"] {
            let ordered = format!("{path} {FROM} ORDER BY {path}{direction}");
            let mut every = queried(&svc, ehr, &format!("SELECT {ordered}")).await;
            every.dedup();
            let distinct = queried(&svc, ehr, &format!("SELECT DISTINCT {ordered}")).await;
            assert_eq!(distinct, every, "{ordered}");
            let first = queried(&svc, ehr, &format!("SELECT DISTINCT {ordered} LIMIT 1")).await;
            assert_eq!(first, every[..1], "the first of {ordered}");
        }
    }
    let first = queried(
        &svc,
        ehr,
        &format!("SELECT DISTINCT {time} {FROM} ORDER BY {time} LIMIT 1"),
    )
    .await;
    assert_eq!(first, [json!(["2026-06-01T10:00:00+02:00"])]);
    let whole = queried(&svc, ehr, &format!("SELECT DISTINCT c {FROM} ORDER BY c")).await;
    assert_eq!(whole.len(), 4, "a whole object is answered");
}

/// A function that gives a text compares with a date/time in an ELEMENT as a
/// literal of that text does, on either side, by the class of each stored value
/// (#8496, QUERY master03 §Dates and Times).
#[tokio::test]
async fn a_text_function_compares_with_the_dates_of_an_element() {
    let (_db, svc, ehr) = setup().await;
    let start = "2019-03-01T10:00:00Z";
    for (name, class, value) in [
        ("date", "DV_DATE", "2019-04-10"),
        ("instant", "DV_DATE_TIME", "2019-04-10T18:00:00Z"),
        ("text", "DV_TEXT", "2019-04-10"),
        ("time", "DV_TIME", "10:00:00"),
    ] {
        let value = json!({ "_type": class, "value": value });
        commit(&svc, ehr, name, start, value).await;
    }
    let day = "SUBSTRING(c/context/start_time/value, 1, 10)";
    for item in [ITEM.to_owned(), format!("{ITEM}/value")] {
        for (condition, want) in [
            (format!("{item} >= {day}"), &["date", "instant", "text"][..]),
            (format!("{day} <= {item}"), &["date", "instant", "text"]),
            (format!("{item} != {day}"), &["date", "instant", "text"]),
            (format!("{item} < {day}"), &[]),
            (format!("{item} = {day}"), &[]),
            (
                format!("{item} = CONCAT('2019-04', '-10')"),
                &["date", "text"],
            ),
            (
                format!("CONCAT('2019-04', '-10') = {item}"),
                &["date", "text"],
            ),
            (
                format!("{item} >= CONCAT('2019', '')"),
                &["date", "instant", "text"],
            ),
            (
                format!("{item} = SUBSTRING(c/context/start_time/value, 12, 5)"),
                &["time"],
            ),
            // AQL is silent on a date/time beside a string that names none; the answer of the
            // earlier candidates stays: the `value` of each compares by its text.
            (
                format!("{item} != CONCAT('un', 'known')"),
                &["date", "instant", "text", "time"],
            ),
            (
                format!("CONCAT('un', 'known') > {item}"),
                &["date", "instant", "text", "time"],
            ),
        ] {
            // A whole value has no string of its own, and a whole text is unknown to every one.
            let want: Vec<&str> = if item != ITEM {
                want.to_vec()
            } else if condition.contains("known") {
                Vec::new()
            } else {
                want.iter()
                    .copied()
                    .filter(|name| *name != "text")
                    .collect()
            };
            let got = kept(&svc, ehr, &condition).await;
            assert_eq!(got, want, "{condition}");
        }
    }
}

/// The date-times and times of documents of a template compare with a text a
/// function gives as with the literal (#8496).
#[tokio::test]
async fn a_text_function_compares_with_the_dates_of_a_template() {
    let (_db, svc) = crate::fixtures::service().await;
    let each = |class: &str, texts: [&str; 3]| {
        texts.map(|value| json!({ "_type": class, "value": value }))
    };
    let instants = [
        "2026-06-01T10:00:00Z",
        "2026-06-02T00:00:00+14:00",
        "2026-06-01T10:30:00Z",
    ];
    let times = ["104500", "10:45:00", "1030"];
    of_a_template(
        &svc,
        "../dv_date_time_open",
        &each("DV_DATE_TIME", instants),
    )
    .await;
    of_a_template(&svc, "../dv_time_open", &each("DV_TIME", times)).await;
    for (literal, function, found) in [
        (
            "'2026-06-01T10:00:00Z'",
            "CONCAT('2026-06-01', 'T10:00:00Z')",
            2,
        ),
        ("'10:45'", "SUBSTRING('at 10:45', 4)", 2),
        ("'2030'", "CONCAT('20', '30')", 0),
    ] {
        for path in [ITEM.to_owned(), format!("{ITEM}/value")] {
            let mut answers = Vec::new();
            for given in [literal, function] {
                let aql = format!("SELECT c/uid/value {FROM} WHERE {path} = {given}");
                let rows = svc
                    .execute_aql(&aql, None, &AqlQueryRequest::default())
                    .await
                    .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
                    .result_set
                    .to_value()
                    .expect("the result set renders")["rows"]
                    .as_array()
                    .expect("rows")
                    .len();
                answers.push(rows);
            }
            assert_eq!(answers, [found, found], "{path} = {function}");
        }
    }
}

/// A name that begins as a date and goes on as a long number fails no query of
/// a time with a function of it: its row is unknown and the others answer
/// (#8496).
#[tokio::test]
async fn a_function_of_an_odd_text_fails_no_query() {
    let (_db, svc, ehr) = setup().await;
    for name in ["20260601 12345678901234567890", "2018-01-01", "BP"] {
        commit(&svc, ehr, name, "2019-03-01T10:00:00Z", quantity(1.0)).await;
    }
    for condition in [
        "c/context/start_time/value > CONCAT(c/name/value, '')",
        "CONCAT(c/name/value, '') < c/context/start_time/value",
    ] {
        assert_eq!(
            kept(&svc, ehr, condition).await,
            ["2018-01-01"],
            "{condition}"
        );
    }
}

/// The pages of a `SELECT DISTINCT` hold every row once where its keys tie, and
/// keep the order of keys in two directions, one without a value included
/// (#8491, QUERY master03 §LIMIT).
#[tokio::test]
async fn the_pages_of_a_distinct_hold_every_row_once() {
    let (_db, svc, ehr) = setup().await;
    let start = "2019-03-01T10:00:00Z";
    let none = json!({ "_type": "DV_TEXT", "value": "none" });
    for (name, value) in [
        ("d", quantity(2.0)),
        ("b", none),
        ("a", quantity(1.0)),
        ("c", quantity(2.0)),
    ] {
        commit(&svc, ehr, name, start, value).await;
    }
    let time = "c/context/start_time/value";
    let magnitude = format!("{ITEM}/magnitude");
    for (columns, order, want) in [
        (
            format!("c/name/value, {time}"),
            time.to_owned(),
            ["a", "b", "c", "d"],
        ),
        (
            format!("c/name/value, {magnitude}"),
            format!("{magnitude} DESC, c/name/value"),
            ["b", "c", "d", "a"],
        ),
        (
            format!("c/name/value, {magnitude}"),
            format!("{magnitude}, c/name/value DESC"),
            ["a", "d", "c", "b"],
        ),
    ] {
        let mut paged = Vec::new();
        for offset in 0..5 {
            let aql = format!(
                "SELECT DISTINCT {columns} {FROM} ORDER BY {order} LIMIT 1 OFFSET {offset}"
            );
            let page = queried(&svc, ehr, &aql).await;
            paged.extend(page.into_iter().map(|row| row[0].clone()));
        }
        assert_eq!(paged, want, "ORDER BY {order}");
    }
}

/// A function reads a step below a source in a sorted page as in the whole answer,
/// alone, beside the plain path and inside another function (#8647).
#[tokio::test]
async fn a_function_of_a_step_answers_in_a_sorted_page() {
    let (_db, svc, ehr) = setup().await;
    for (name, start) in [
        ("b", "2019-03-02T10:00:00Z"),
        ("a", "2019-03-01T10:00:00Z"),
        ("c", "2019-03-03T10:00:00Z"),
    ] {
        commit(&svc, ehr, name, start, quantity(81.5)).await;
    }
    let from = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o";
    let step = "o/data[at0001]/name/value";
    for columns in [
        format!("c/name/value, LENGTH({step})"),
        format!("c/name/value, {step}, LENGTH({step})"),
        format!("c/name/value, CONCAT(c/name/value, CONCAT({step}, 'x')), {step}"),
        format!("c/name/value, LENGTH({step}), c/context/start_time/value"),
    ] {
        for key in ["c/name/value", "c/context/start_time/value"] {
            let whole = queried(&svc, ehr, &format!("SELECT {columns} {from}")).await;
            let page = queried(
                &svc,
                ehr,
                &format!("SELECT {columns} {from} ORDER BY {key} LIMIT 2"),
            )
            .await;
            let want: Vec<Value> = ["a", "b"]
                .into_iter()
                .filter_map(|name| whole.iter().find(|row| row[0] == name).cloned())
                .collect();
            assert_eq!(page, want, "{columns} by {key}");
            assert!(!page[0][1].is_null(), "{columns}: {page:?}");
        }
    }
}
