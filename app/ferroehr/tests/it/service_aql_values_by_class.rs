// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored value compares and orders by the class of what is stored, whatever
//! else the path may hold, executed against a real PostgreSQL.
//!
//! - The `value` of an `ELEMENT`'s date/time compares by its instant, through
//!   another offset, the basic format and a reduced precision (QUERY master03
//!   §Dates and Times; #8488).
//! - Two paths, or a path and a function, compare by the class both values have
//!   (§Identified expression; #8489).
//! - `MIN` and `MAX` answer the extreme by class, and its type (§MIN, §MAX;
//!   #8490).
//! - `matches` is the `OR` of the equalities with its items (§matches; #8494).
//! - A whole text, code or Boolean is unknown to a literal and never read by its
//!   JSON (#8495), and the `value` of a date/time compares by its text with a
//!   string that names none. AQL is silent on both; the answer of the earlier
//!   candidates stays.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, uv};

pub(crate) const FROM: &str = "FROM EHR e CONTAINS COMPOSITION c \
                    CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.minimal.v1]";

/// The whole value of the ELEMENT every composition has.
pub(crate) const WHOLE: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";
/// The `value` below it.
pub(crate) const INNER: &str =
    "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/value";
/// The whole value of a second ELEMENT, which some compositions have.
pub(crate) const OTHER: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0005]/value";

pub(crate) fn data_value(class: &str, value: &Value) -> Value {
    json!({ "_type": class, "value": value })
}

fn coded(value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": "at0010",
        },
    })
}

pub(crate) fn ordinal(value: i64) -> Value {
    json!({ "_type": "DV_ORDINAL", "value": value, "symbol": coded("symbol") })
}

pub(crate) fn count(magnitude: i64) -> Value {
    json!({ "_type": "DV_COUNT", "magnitude": magnitude })
}

pub(crate) fn quantity(magnitude: f64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" })
}

pub(crate) fn text(value: &str) -> Value {
    data_value("DV_TEXT", &json!(value))
}

pub(crate) fn date_time(value: &str) -> Value {
    data_value("DV_DATE_TIME", &json!(value))
}

/// A composition `name` whose ELEMENT holds `value`.
pub(crate) fn holding(name: &str, value: Value) -> Value {
    let mut c = observation_composition(name, 0.0);
    c["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] = value;
    c
}

/// A composition `name` whose two ELEMENTs hold `one` and `other`.
pub(crate) fn pair(name: &str, one: Value, other: Value) -> Value {
    let mut c = holding(name, one);
    let items = &mut c["content"][0]["data"]["events"][0]["data"]["items"];
    let mut second = items[0].clone();
    second["archetype_node_id"] = json!("at0005");
    second["value"] = other;
    items
        .as_array_mut()
        .expect("the tree holds items")
        .push(second);
    c
}

/// One value of each class and type, each under the name a case gives it.
fn every_value() -> Vec<Value> {
    [
        ("text", text("beta")),
        ("coded", coded("gamma")),
        ("text_date", text("2026-06-01T09:00:00Z")),
        ("text_ten", text("10")),
        ("date", data_value("DV_DATE", &json!("2026-03-01"))),
        ("month", data_value("DV_DATE", &json!("2026-04"))),
        // 09:00Z in the basic format, and 08:00Z in two zones.
        ("basic", date_time("20260601T090000Z")),
        ("east", date_time("2026-06-01T10:00:00+02:00")),
        ("utc", date_time("2026-06-01T08:00:00Z")),
        ("time", data_value("DV_TIME", &json!("10:30:00"))),
        ("duration", data_value("DV_DURATION", &json!("P1D"))),
        ("nine", ordinal(9)),
        ("ten", ordinal(10)),
        (
            "scale",
            json!({ "_type": "DV_SCALE", "value": 9.5, "symbol": coded("symbol") }),
        ),
        ("count", count(10)),
        ("quantity", quantity(9.0)),
        ("yes", data_value("DV_BOOLEAN", &json!(true))),
    ]
    .into_iter()
    .map(|(name, value)| holding(name, value))
    .collect()
}

pub(crate) async fn seeded(svc: &FerroEhrService, compositions: Vec<Value>) -> EhrId {
    let ehr = create_ehr(svc).await;
    for body in compositions {
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .unwrap_or_else(|e| panic!("commit {}: {e:?}", body["name"]["value"]));
    }
    ehr
}

/// The rows `aql` answers over `ehr`.
pub(crate) async fn rows(
    svc: &FerroEhrService,
    ehr: &EhrId,
    aql: &str,
    params: &BTreeMap<String, Value>,
) -> Vec<Value> {
    let request = AqlQueryRequest {
        ehr_ids: vec![*ehr],
        parameters: params.clone(),
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// The names of the compositions `condition` keeps.
pub(crate) async fn kept(
    svc: &FerroEhrService,
    ehr: &EhrId,
    condition: &str,
    params: &BTreeMap<String, Value>,
) -> BTreeSet<String> {
    let aql = format!("SELECT c/name/value {FROM} WHERE {condition}");
    rows(svc, ehr, &aql, params)
        .await
        .into_iter()
        .map(|row| row[0].as_str().expect("a name").to_owned())
        .collect()
}

pub(crate) fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

/// Every type against every operator, on the `value` of the data value: a
/// date/time by its instant, a number as a number, a text as text, and a value
/// of another class in no row of an ordering (#8488).
#[tokio::test]
async fn the_value_of_an_element_compares_by_its_class() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seeded(&svc, every_value()).await;
    let cases: [(&str, &[&str]); 21] = [
        // NOTE: AQL is silent on a date/time beside a string that names none; the answer of
        // the earlier candidates stays: every `value` that is a String compares by its text.
        ("< '2'", &["text_ten", "time"]),
        (
            "!= 'beta'",
            &[
                "coded",
                "text_date",
                "text_ten",
                "date",
                "month",
                "basic",
                "east",
                "utc",
                "time",
                "duration",
                "nine",
                "ten",
                "scale",
                "yes",
            ],
        ),
        (
            "> '2026-06-01T08:30:00Z'",
            &["basic", "text_date", "text", "coded", "duration"],
        ),
        ("= '2026-06-01T08:00:00Z'", &["east", "utc"]),
        ("= '20260601T100000+0200'", &["east", "utc"]),
        ("= '2026-06-01T09:00:00Z'", &["basic", "text_date"]),
        ("< '2026-03-15'", &["date", "text_ten"]),
        ("<= '2026-04'", &["date", "month", "text_ten"]),
        (
            ">= '2026-04'",
            &[
                "month",
                "basic",
                "east",
                "utc",
                "text_date",
                "text",
                "coded",
                "duration",
            ],
        ),
        ("= '2026-04-01'", &["month"]),
        ("= '10:30'", &["time"]),
        ("< '10:45'", &["time", "text_ten"]),
        ("= 'beta'", &["text"]),
        ("= 10", &["ten"]),
        ("!= 10", &["nine", "scale"]),
        ("> 9", &["ten", "scale"]),
        ("<= 9.5", &["nine", "scale"]),
        ("= true", &["yes"]),
        ("!= true", &[]),
        ("LIKE '2026-06-01T*'", &["text_date", "east", "utc"]),
        ("LIKE 'P*'", &["duration"]),
    ];
    for (test, want) in cases {
        let condition = format!("{INNER} {test}");
        let got = kept(&svc, &ehr, &condition, &BTreeMap::new()).await;
        assert_eq!(got, set(want), "{condition}");
    }
    // The text `2026-06-01T09:00:00Z` lies between the two bounds as a text, though the instant it
    // spells does not: a `DV_TEXT` compares by its text, with a date as with any string.
    let window =
        format!("{INNER} >= '2026-06-01T07:30:00Z' AND {INNER} < '2026-06-01T10:30:00+02:00'");
    let got = kept(&svc, &ehr, &window, &BTreeMap::new()).await;
    assert_eq!(got, set(&["east", "utc", "text_date"]), "{window}");
    // A value of another class is unknown, which NOT leaves unknown.
    let negated = format!("NOT {INNER} > 9");
    let got = kept(&svc, &ehr, &negated, &BTreeMap::new()).await;
    assert_eq!(got, set(&["nine"]), "{negated}");
}

/// The whole data value compares with a literal of its kind, a number or a
/// date/time, and with no other: AQL is silent on a whole text, Boolean or
/// duration beside a string or a Boolean, and the answer of the earlier
/// candidates stays (#5751, #8495). `LIKE` reads its string (§LIKE).
#[tokio::test]
async fn a_whole_value_compares_by_its_class() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seeded(&svc, every_value()).await;
    let cases: [(&str, &[&str]); 16] = [
        ("> '2026-06-01T08:30:00Z'", &["basic"]),
        ("= '2026-06-01T08:00:00Z'", &["east", "utc"]),
        ("= '2026-06-01T09:00:00Z'", &["basic"]),
        ("= 'beta'", &[]),
        ("!= 'beta'", &[]),
        ("< '2'", &[]),
        ("= 'P1D'", &[]),
        ("= 10", &["ten", "count"]),
        ("> 9", &["ten", "scale", "count", "duration"]),
        ("= '10:30:00'", &["time"]),
        ("= true", &[]),
        ("!= true", &[]),
        ("< true", &[]),
        ("LIKE '2026-06-01T*'", &["text_date", "east", "utc"]),
        ("LIKE '*DV_*'", &[]),
        ("LIKE 'gam*'", &["coded"]),
    ];
    for (test, want) in cases {
        let condition = format!("{WHOLE} {test}");
        let got = kept(&svc, &ehr, &condition, &BTreeMap::new()).await;
        assert_eq!(got, set(want), "{condition}");
    }
    for test in ["= 'beta'", "< '2'", "= true", "matches {'beta', true}"] {
        let negated = format!("NOT {WHOLE} {test}");
        let got = kept(&svc, &ehr, &negated, &BTreeMap::new()).await;
        assert_eq!(got, set(&[]), "{negated}");
    }
}

/// `matches` answers the rows of the `OR` of its equalities, under `NOT` too,
/// for a literal and for a parameter of the same value (#8494).
#[tokio::test]
async fn matches_is_the_or_of_its_equalities() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seeded(&svc, every_value()).await;
    let lists: [&[Value]; 13] = [
        &[json!("beta"), json!("10:30")],
        &[json!("beta"), json!("2026-03-01"), json!("11:00")],
        &[json!("103000"), json!("2026-04")],
        &[json!("P1D"), json!("10")],
        &[json!("1030"), json!("2026"), json!("beta")],
        &[json!("2026-03-01")],
        &[json!("2026-03-01"), json!("2026-06-01T08:00:00Z")],
        &[json!("2026-06-01T09:00:00Z"), json!("beta")],
        &[json!(10)],
        &[json!(9.0), json!(9.5)],
        &[json!(10), json!("beta"), json!("10:30"), json!(true)],
        &[json!("10"), json!("gamma")],
        &[json!("absent")],
    ];
    for path in [INNER, WHOLE] {
        for items in lists {
            let written: Vec<String> = items
                .iter()
                .map(|item| match item {
                    Value::String(s) => format!("'{s}'"),
                    other => other.to_string(),
                })
                .collect();
            let params: BTreeMap<String, Value> = items
                .iter()
                .enumerate()
                .map(|(i, item)| (format!("p{i}"), item.clone()))
                .collect();
            let named: Vec<String> = params.keys().map(|name| format!("${name}")).collect();
            let either: Vec<String> = written.iter().map(|v| format!("{path} = {v}")).collect();
            for not in ["", "NOT "] {
                let none = BTreeMap::new();
                let or = format!("{not}({})", either.join(" OR "));
                let want = kept(&svc, &ehr, &or, &none).await;
                let list = format!("{not}{path} matches {{{}}}", written.join(", "));
                assert_eq!(kept(&svc, &ehr, &list, &none).await, want, "{list}");
                let bound = format!("{not}{path} matches {{{}}}", named.join(", "));
                assert_eq!(
                    kept(&svc, &ehr, &bound, &params).await,
                    want,
                    "{bound} of {items:?}"
                );
            }
        }
    }
    for (condition, want) in [
        (format!("{WHOLE} matches {{'2026-03-01'}}"), &["date"][..]),
        (format!("{WHOLE} matches {{10}}"), &["ten", "count"]),
        (
            format!("{INNER} matches {{'2026-06-01T08:00:00Z', 9}}"),
            &["east", "utc", "nine"],
        ),
    ] {
        let got = kept(&svc, &ehr, &condition, &BTreeMap::new()).await;
        assert_eq!(got, set(want), "{condition}");
    }
}

/// `ORDER BY`, `MIN` and `MAX` go by the instant of a date/time and by the
/// number of an ordinal, and `MIN` and `MAX` answer a value of the type they
/// read (#8488, #8490).
#[tokio::test]
async fn the_order_and_the_extremes_go_by_class() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut stored = every_value();
    stored.push(holding("quantity_ten", quantity(10.0)));
    stored.push(holding("text_alpha", text("alpha")));
    let ehr = seeded(&svc, stored).await;
    let none = BTreeMap::new();
    let dates = "'basic', 'east', 'date', 'month'";
    let ordinals = "'ten', 'scale', 'nine'";
    for path in [INNER, WHOLE] {
        for (names, want) in [
            (dates, ["date", "month", "east", "basic"].as_slice()),
            (ordinals, &["nine", "scale", "ten"]),
            ("'text', 'text_alpha'", &["text_alpha", "text"]),
        ] {
            let from = format!("SELECT c/name/value {FROM} WHERE c/name/value matches {{{names}}}");
            let up: Vec<Value> = want.iter().map(|name| json!([name])).collect();
            let down: Vec<Value> = up.iter().rev().cloned().collect();
            let asc = format!("{from} ORDER BY {path}");
            assert_eq!(rows(&svc, &ehr, &asc, &none).await, up, "{asc}");
            let desc = format!("{from} ORDER BY {path} DESC");
            assert_eq!(rows(&svc, &ehr, &desc, &none).await, down, "{desc}");
            let first = format!("{asc} LIMIT 1");
            assert_eq!(rows(&svc, &ehr, &first, &none).await, up[..1], "{first}");
        }
        for (names, least, most) in [
            (dates, json!("2026-03-01"), json!("20260601T090000Z")),
            (ordinals, json!(9), json!(10)),
            ("'text', 'text_alpha'", json!("alpha"), json!("beta")),
            ("'none'", Value::Null, Value::Null),
        ] {
            extremes(&svc, &ehr, path, names, &least, &most).await;
        }
    }
    let quantities = "'quantity', 'quantity_ten'";
    extremes(&svc, &ehr, WHOLE, quantities, &json!(9), &json!(10)).await;
    extremes(&svc, &ehr, WHOLE, "'count'", &json!(10), &json!(10)).await;
    extremes(
        &svc,
        &ehr,
        "c/name",
        "'nine', 'ten'",
        &json!("nine"),
        &json!("ten"),
    )
    .await;
}

/// Asserts `MIN` and `MAX` of `path` over the compositions `names`, alone and
/// beside each other.
async fn extremes(
    svc: &FerroEhrService,
    ehr: &EhrId,
    path: &str,
    names: &str,
    least: &Value,
    most: &Value,
) {
    for (columns, want) in [
        (format!("MIN({path})"), json!([least])),
        (format!("MAX({path})"), json!([most])),
        (format!("MIN({path}), MAX({path})"), json!([least, most])),
    ] {
        let aql = format!("SELECT {columns} {FROM} WHERE c/name/value matches {{{names}}}");
        let got = rows(svc, ehr, &aql, &BTreeMap::new()).await;
        assert_eq!(got.len(), 1, "{aql}: one row");
        let same = got[0]
            .as_array()
            .expect("a row")
            .iter()
            .zip(want.as_array().expect("a row"))
            .all(|(got, want)| match (got.as_f64(), want.as_f64()) {
                // `10` and `10.0` are one number (QUERY master03 §Real data).
                (Some(got), Some(want)) => (got - want).abs() < f64::EPSILON,
                _ => got == want,
            });
        assert!(same, "{aql}: {} for {want}", got[0]);
    }
}

/// Two paths compare by the class both values have, `a op b` as its mirror
/// image does, inside one entry (#8489).
#[tokio::test]
async fn two_paths_compare_by_the_class_both_have() {
    let (_db, svc) = crate::fixtures::service().await;
    let early = "2026-06-01T10:00:00+02:00";
    let ehr = seeded(
        &svc,
        vec![
            pair("ordinals", ordinal(10), ordinal(9)),
            pair("counts", count(10), count(9)),
            pair("quantities", quantity(10.0), quantity(9.0)),
            pair("number_kinds", ordinal(10), count(9)),
            // 09:00Z after 08:00Z, the other way round as text.
            pair("dates", date_time("2026-06-01T09:00:00Z"), date_time(early)),
            pair("texts", text("beta"), text("alpha")),
            pair("same", date_time("2026-06-01T08:00:00Z"), date_time(early)),
            pair("mixed", ordinal(10), text("9")),
        ],
    )
    .await;
    let none = BTreeMap::new();
    let mirrored = [
        ("=", "="),
        ("!=", "!="),
        ("<", ">"),
        (">", "<"),
        ("<=", ">="),
        (">=", "<="),
    ];
    // `number_kinds` is an ordinal and a count, which are not strictly comparable.
    // Two whole texts are unknown to each other: AQL is silent, and the answer of the earlier
    // candidates stays.
    let greater = ["ordinals", "counts", "quantities", "dates"];
    for (inner, held) in [
        // A count and a quantity have no `value`.
        ("/value", &["ordinals", "dates", "texts"][..]),
        ("", &greater[..]),
    ] {
        let (one, other) = (format!("{WHOLE}{inner}"), format!("{OTHER}{inner}"));
        for (op, mirror) in mirrored {
            let mut want = match op {
                ">" | "!=" | ">=" => set(held),
                _ => BTreeSet::new(),
            };
            if matches!(op, "=" | "<=" | ">=") {
                want.insert("same".to_owned());
            }
            for condition in [
                format!("{one} {op} {other}"),
                format!("{other} {mirror} {one}"),
            ] {
                let got = kept(&svc, &ehr, &condition, &none).await;
                assert_eq!(got, want, "{condition}");
            }
        }
    }
}

/// The string of one path is to a date/time of another what the literal of it
/// is: an instant where it names one, and a text where it names none. AQL is
/// silent on it; the answer of the earlier candidates stays (#8489).
#[tokio::test]
async fn a_string_of_another_path_compares_as_its_literal() {
    let (_db, svc) = crate::fixtures::service().await;
    let date = |value: &str| data_value("DV_DATE", &json!(value));
    let ehr = seeded(
        &svc,
        vec![
            pair("unknown", date("2026-06-01"), text("unknown")),
            pair("before", date("2026-06-01"), text("2026-06-02")),
            pair(
                "same",
                date_time("2026-06-01T10:00:00+02:00"),
                text("2026-06-01T08:00:00Z"),
            ),
            // A time is unknown to a date, written as either.
            pair(
                "time",
                data_value("DV_TIME", &json!("10:30:00")),
                text("2026-06-01"),
            ),
            pair("number", ordinal(10), text("unknown")),
        ],
    )
    .await;
    let (one, other) = (format!("{WHOLE}/value"), format!("{OTHER}/value"));
    for (op, mirror, want) in [
        ("<", ">", &["unknown", "before"][..]),
        ("!=", "!=", &["unknown", "before"]),
        ("=", "=", &["same"]),
        ("<=", ">=", &["unknown", "before", "same"]),
        (">", "<", &[]),
    ] {
        for condition in [
            format!("{one} {op} {other}"),
            format!("{other} {mirror} {one}"),
        ] {
            let got = kept(&svc, &ehr, &condition, &BTreeMap::new()).await;
            assert_eq!(got, set(want), "{condition}");
        }
    }
    // The whole date/time beside a string has no text to fall back on.
    let whole = format!("{WHOLE} <= {OTHER}/value");
    let got = kept(&svc, &ehr, &whole, &BTreeMap::new()).await;
    assert_eq!(got, set(&["before", "same"]), "{whole}");
}

/// A date/time of an ELEMENT compares with one the RM types and with a
/// function, on either side, and two entries compare as one does (#8489).
#[tokio::test]
async fn a_path_compares_with_a_typed_path_and_a_function() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut early = holding("early", date_time("2026-06-01T10:00:00+02:00"));
    early["context"]["start_time"] = date_time("2026-06-01T09:00:00Z");
    let mut number = holding("number", ordinal(3));
    number["context"]["start_time"] = date_time("2026-06-01T09:00:00Z");
    let mut two = holding("two", ordinal(10));
    let mut second = two["content"][0].clone();
    second["name"] = json!({ "_type": "DV_TEXT", "value": "second" });
    second["data"]["events"][0]["data"]["items"][0]["value"] = ordinal(9);
    two["content"]
        .as_array_mut()
        .expect("the content is a list")
        .push(second);
    // AQL is silent on a date kept in a text; the answer of the earlier candidates stays.
    let mut kept_in_a_text = holding("text", text("2019-01-01"));
    kept_in_a_text["context"]["start_time"] = date_time("2026-06-01T09:00:00Z");
    let mut word = holding("word", text("unknown"));
    word["context"]["start_time"] = date_time("2026-06-01T09:00:00Z");
    let ehr = seeded(&svc, vec![early, number, two, kept_in_a_text, word]).await;
    let none = BTreeMap::new();
    for (condition, want) in [
        (
            format!("{INNER} < c/context/start_time/value"),
            &["early", "text"][..],
        ),
        (
            format!("c/context/start_time/value > {INNER}"),
            &["early", "text"],
        ),
        (
            format!("c/context/start_time > {INNER}"),
            &["early", "text"],
        ),
        // A string that names no date compares with the text of one, on either side.
        (format!("{INNER} > c/context/start_time/value"), &["word"]),
        (format!("c/context/start_time/value < {INNER}"), &["word"]),
        (
            format!("{INNER} != c/context/start_time/value"),
            &["early", "text", "word"],
        ),
        (
            format!("{INNER} > c/context/start_time/value AND {INNER} < '9999-12-31'"),
            &[],
        ),
        (format!("{WHOLE} != c/context/start_time/value"), &["early"]),
        (format!("c/context/start_time < {INNER}"), &[]),
        (format!("{WHOLE} < c/context/start_time"), &["early"]),
        (format!("{WHOLE} >= c/context/start_time"), &[]),
        (format!("{INNER} = c/name/value"), &[]),
        (format!("{WHOLE} > NOW()"), &[]),
        (format!("{WHOLE} != NOW()"), &["early"]),
        (
            format!("{INNER} != NOW()"),
            &["early", "number", "two", "text", "word"],
        ),
        (format!("{INNER} >= LENGTH(c/name/value)"), &["two"]),
    ] {
        let got = kept(&svc, &ehr, &condition, &none).await;
        assert_eq!(got, set(want), "{condition}");
    }
    let between = format!(
        "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS (OBSERVATION o AND OBSERVATION o1) WHERE {INNER} > {}",
        INNER.replacen("o/", "o1/", 1)
    );
    assert_eq!(rows(&svc, &ehr, &between, &none).await, [json!(["two"])]);
}

/// A whole text or code a path always names is unknown to a literal, in `WHERE`
/// and in a class predicate, under `!=` and `NOT` too: AQL is silent, `=` keeps
/// the answer of the earlier candidates, and `!=` kept every row by the JSON
/// (#8495). Two of them are unknown to each other, and an order goes by the string.
#[tokio::test]
async fn a_whole_text_or_code_is_unknown_to_a_literal() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seeded(
        &svc,
        vec![
            observation_composition("Report", 1.0),
            observation_composition("Letter", 2.0),
        ],
    )
    .await;
    let none = BTreeMap::new();
    for (condition, want) in [
        ("c/name = 'Report'", &[][..]),
        ("c/name != 'Report'", &[]),
        ("NOT c/name = 'Report'", &[]),
        ("c/name matches {'Report', 'Other'}", &[]),
        ("NOT c/name matches {'Report', 'Other'}", &[]),
        ("c/name != 5", &[]),
        ("c/name > 'M'", &[]),
        ("c/name != CONCAT('Rep', 'ort')", &[]),
        ("c/name != c/name/value", &[]),
        ("c/language = 'en'", &[]),
        ("c/language != 'en'", &[]),
        ("c/name/value = 'Report'", &["Report"]),
        ("c/name/value != 'Report'", &["Letter"]),
        ("c/language/code_string = 'en'", &["Report", "Letter"]),
        ("c/name = o/name", &[]),
        ("c/name != o/name", &[]),
        ("c/name = c/name", &[]),
        ("c/name LIKE 'Rep*'", &["Report"]),
        ("c/name LIKE '*DV_TEXT*'", &[]),
        ("LENGTH(c/name) = 6", &["Report", "Letter"]),
    ] {
        assert_eq!(
            kept(&svc, &ehr, condition, &none).await,
            set(want),
            "{condition}"
        );
    }
    for (from, want) in [
        ("COMPOSITION c[name = 'Report']", &[][..]),
        ("COMPOSITION c[name != 'Report']", &[]),
        (
            "COMPOSITION c[name/value != 'Report']",
            &[json!(["Letter"])],
        ),
        (
            "VERSION v CONTAINS COMPOSITION c WHERE v/commit_audit/description = 'x'",
            &[],
        ),
        (
            "VERSION v CONTAINS COMPOSITION c WHERE v/commit_audit/description != 5",
            &[],
        ),
        (
            "VERSION v[commit_audit/description = 'x'] CONTAINS COMPOSITION c",
            &[],
        ),
        (
            "VERSION v[commit_audit/description != 'x'] CONTAINS COMPOSITION c",
            &[],
        ),
        (
            "VERSION v[commit_audit/reason != 'x'] CONTAINS COMPOSITION c",
            &[],
        ),
    ] {
        let aql = format!("SELECT c/name/value FROM EHR e CONTAINS {from}");
        assert_eq!(rows(&svc, &ehr, &aql, &none).await, want, "{aql}");
    }
    let ordered = format!("SELECT c/name/value {FROM} ORDER BY c/name DESC");
    assert_eq!(
        rows(&svc, &ehr, &ordered, &none).await,
        [json!(["Report"]), json!(["Letter"])]
    );
}

/// A predicate on an `ELEMENT` compares its date/time by the instant, as `WHERE`
/// does (§Standard predicate; #8488).
#[tokio::test]
async fn a_predicate_compares_the_value_by_its_class() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seeded(&svc, every_value()).await;
    let none = BTreeMap::new();
    for (predicate, want) in [
        ("value/value = '2026-06-01T08:00:00Z'", &["east", "utc"][..]),
        ("value/value > 9", &["ten", "scale"]),
        ("value = 'beta'", &[]),
    ] {
        let aql = format!("SELECT c/name/value {FROM} CONTAINS ELEMENT el[{predicate}]");
        let got: BTreeSet<String> = rows(&svc, &ehr, &aql, &none)
            .await
            .into_iter()
            .map(|row| row[0].as_str().expect("a name").to_owned())
            .collect();
        assert_eq!(got, set(want), "{aql}");
    }
}

/// An equality with a date answers over the population, where it enters by the
/// index of texts, as it does without that entry.
#[tokio::test]
async fn an_equality_with_an_instant_finds_every_text_of_it_through_the_index() {
    let (_db, svc) = crate::fixtures::service().await;
    seeded(&svc, every_value()).await;
    let answered = async |condition: String| -> BTreeSet<String> {
        let aql = format!("SELECT c/name/value {FROM} WHERE {condition}");
        svc.execute_aql(&aql, None, &AqlQueryRequest::default())
            .await
            .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
            .result_set
            .to_value()
            .expect("the result set renders")["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row[0].as_str().expect("a name").to_owned())
            .collect()
    };
    for (test, want) in [
        ("= '2026-06-01T08:00:00Z'", &["east", "utc"][..]),
        ("= '20260601T110000+0200'", &["basic"]),
        ("= '2026-06-01T09:00:00Z'", &["basic", "text_date"]),
        ("= '20260301'", &["date"]),
        ("matches {'2026-04-01', 'beta'}", &["month", "text"]),
        ("= '10:30'", &["time"]),
    ] {
        let one = format!("{INNER} {test}");
        assert_eq!(answered(one.clone()).await, set(want), "{one}");
        assert_eq!(
            answered(format!("{one} OR {one}")).await,
            set(want),
            "{one}"
        );
    }
}
