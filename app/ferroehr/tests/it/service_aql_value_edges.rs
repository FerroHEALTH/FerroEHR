// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The edges of comparing a stored value by its class, executed against a real
//! PostgreSQL, over hand-made values and over documents of real templates.
//!
//! - No stored text, however much it looks like a date, fails a query.
//! - A time in the basic format or of the hour alone equals itself, and what a
//!   text such as `2026` names depends on the data value it stands in (QUERY
//!   master03 §Dates and Times; BASE `foundation_types` master06 §Time Types).
//! - Two whole values compare only where the RM calls them strictly comparable
//!   (RM `data_types` `DV_ORDERED.is_strictly_comparable_to`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{ckm_example, create_ehr, uv};
use crate::service_aql_values_by_class::{
    FROM, INNER, OTHER, WHOLE, count, data_value, date_time, holding, kept, ordinal, pair,
    quantity, rows, seeded, set, text,
};

/// The rows `aql` answers over the population.
async fn everywhere(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// The first cells of `rows`, strings all.
fn first_cells(rows: Vec<Value>) -> BTreeSet<String> {
    rows.into_iter()
        .map(|row| row[0].as_str().expect("a string").to_owned())
        .collect()
}

/// Asserts that `condition` keeps `want` in the EHR, over the population through
/// the index, and over the population without that entry (an `OR` has none).
async fn keeps(svc: &FerroEhrService, ehr: &EhrId, condition: &str, want: &[&str]) {
    let got = kept(svc, ehr, condition, &BTreeMap::new()).await;
    assert_eq!(got, set(want), "{condition}: in the EHR");
    let select = format!("SELECT c/name/value {FROM} WHERE");
    for test in [
        condition.to_owned(),
        format!("({condition} OR {condition})"),
    ] {
        let got = first_cells(everywhere(svc, &format!("{select} {test}")).await);
        assert_eq!(got, set(want), "{test}: over the population");
    }
}

/// Texts that begin as a date or a time does and are none.
fn odd_texts() -> Vec<String> {
    let mut texts: Vec<String> = [
        "20260601 12345678901234567890",
        "2026-06-01 99999999999999999999",
        "2026-06-01T99:99:99",
        "2026-06-01T1e400",
        "2026-06-01 +99:99",
        "20260601T",
        "T99999999999999999999",
        "T1234567890123456789012345678901234567890",
        "10:99999999999999999999",
        "10:30:99999999999999999999",
        "2026-13-45",
        "0000-00-00",
        "0000",
        "2026-06-01 BC",
        "2026-06-01T10:00:00 Europe/Amsterdam",
        "infinity",
        "12",
        "T",
        "P99999999999999999999Y",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    texts.push(format!("20260601 {}", "9".repeat(400)));
    texts.push(format!("2026-06-01T10:00:00.{}", "1".repeat(20_000)));
    texts.push(format!("10:30:00.{}", "1".repeat(20_000)));
    texts
}

/// A stored text that looks like a date and is none fails no query of anybody:
/// the date beside it is found, by the index too.
#[tokio::test]
async fn a_text_that_is_no_date_fails_no_query() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut stored: Vec<Value> = odd_texts()
        .iter()
        .map(|odd| holding("odd", text(odd)))
        .collect();
    stored.push(holding("date", data_value("DV_DATE", &json!("2026-06-01"))));
    stored.push(holding("time", data_value("DV_TIME", &json!("10:30:00"))));
    stored.push(holding("later", data_value("DV_TIME", &json!("13:00:00"))));
    stored.push(holding("number", ordinal(3)));
    let ehr = seeded(&svc, stored).await;
    for (condition, want) in [
        (format!("{INNER} = '2026-06-01'"), &["date"][..]),
        (format!("{WHOLE} = '2026-06-01'"), &["date"]),
        (format!("{INNER} = '10:30'"), &["time"]),
        (
            format!("{INNER} matches {{'2026-06-01', '10:30', '12'}}"),
            &["date", "time", "odd"],
        ),
    ] {
        keeps(&svc, &ehr, &condition, want).await;
    }
    for path in [INNER, WHOLE] {
        for aql in [
            format!("SELECT c/name/value {FROM} ORDER BY {path}"),
            format!("SELECT MIN({path}), MAX({path}) {FROM}"),
            format!("SELECT c/name/value {FROM} WHERE {path} > '2026-01-01'"),
            format!("SELECT c/name/value {FROM} WHERE {path} != '10:30'"),
            format!("SELECT c/name/value {FROM} WHERE {path} > 1"),
        ] {
            assert!(!everywhere(&svc, &aql).await.is_empty(), "{aql}");
        }
    }
}

/// A time compares by its instant on one day, whatever its format or precision
/// and with its offset applied (RM `data_types` master07 §General Approach: "on
/// the same timeline"), and a text that may be a year or a time is read as what
/// the data value it stands in is. The server of the cases is on UTC.
#[tokio::test]
async fn a_time_equals_itself_in_every_format() {
    let (_db, svc) = crate::fixtures::service().await;
    let time = |value: &str| data_value("DV_TIME", &json!(value));
    let date = |value: &str| data_value("DV_DATE", &json!(value));
    let ehr = seeded(
        &svc,
        vec![
            holding("compact", time("104500")),
            holding("extended", time("10:45:00")),
            holding("minute", time("1045")),
            holding("comma", time("10:45:00,0Z")),
            holding("hour", time("10")),
            holding("hour_east", time("10:00:00+02:00")),
            holding("evening", time("2026")),
            holding("evening_west", time("2026-05:00")),
            holding("year", date("2026")),
            holding("may", date("2026-05-01")),
            holding("code", text("1045")),
            holding("score", text("10")),
            holding("ten", ordinal(10)),
        ],
    )
    .await;
    let quarter = ["compact", "extended", "minute", "comma"];
    for path in [INNER, WHOLE] {
        for (test, times, others) in [
            ("= '104500'", &quarter[..], &[][..]),
            ("= '10:45'", &quarter, &[]),
            ("= 'T11:45:00+01:00'", &quarter, &[]),
            ("= 'T10:45:00+01:00'", &[], &[]),
            // Rounded to the microsecond a timestamp holds, with the index and without.
            ("= '10:44:59.9999999'", &quarter, &[]),
            ("= '1045'", &quarter, &["code"]),
            ("= '08:00Z'", &["hour_east"], &[]),
            ("= '1000+0200'", &["hour_east"], &[]),
            ("< '09:00Z'", &["hour_east"], &[]),
            // 20:26 five hours behind UTC is past midnight there, and does not wrap.
            ("> '23:00Z'", &["evening_west"], &[]),
            ("= '20:26'", &["evening"], &[]),
            ("= '2026'", &["evening"], &["year"]),
            // A month, and no 20:26 five hours behind UTC, which a `T` names.
            ("= '2026-05'", &[], &["may"]),
            ("= 'T2026-05'", &["evening_west"], &[]),
            ("= '2026-05-01'", &[], &["may"]),
            (
                "!= '20:26'",
                &quarter,
                &["hour", "hour_east", "evening_west", "code", "score"],
            ),
            ("matches {'104500', '2026-05-01'}", &quarter, &["may"]),
            ("matches {'20:26', '10:45'}", &quarter, &["evening"]),
            (
                "matches {'08:00Z', '10'}",
                &["hour", "hour_east"],
                &["score"],
            ),
            ("= '10'", &["hour"], &["score"]),
        ] {
            let mut want = [times, others].concat();
            // AQL is silent on a whole text beside a string; the answer of the earlier
            // candidates stays: unknown.
            if path == WHOLE {
                want.retain(|name| !["code", "score"].contains(name));
            }
            // The number of an ordinal compares with a string as it is written
            // where the path ends on the number itself (#6090).
            if path == INNER && ["!= '20:26'", "= '10'", "matches {'08:00Z', '10'}"].contains(&test)
            {
                want.push("ten");
            }
            keeps(&svc, &ehr, &format!("{path} {test}"), &want).await;
        }
        let in_order = ["hour_east", "hour", "compact", "evening", "evening_west"];
        let named = format!("WHERE c/name/value matches {{'{}'}}", in_order.join("', '"));
        let sorted = format!("SELECT c/name/value {FROM} {named} ORDER BY {path}");
        assert_eq!(
            everywhere(&svc, &sorted).await,
            in_order.map(|name| json!([name])),
            "{sorted}"
        );
        let extremes = format!("SELECT MIN({path}), MAX({path}) {FROM} {named}");
        assert_eq!(
            everywhere(&svc, &extremes).await,
            [json!(["10:00:00+02:00", "2026-05:00"])],
            "{extremes}"
        );
    }
}

/// The string of a text beside a time compares by the text, and the whole text
/// is unknown to it, so the times after one are asked for on the whole value.
/// AQL is silent on both; the answers of the earlier candidates stay.
#[tokio::test]
async fn times_are_kept_apart_from_texts_by_the_whole_value() {
    let (_db, svc) = crate::fixtures::service().await;
    let time = |value: &str| data_value("DV_TIME", &json!(value));
    let ehr = seeded(
        &svc,
        vec![
            holding("early", time("09:00:00")),
            holding("late", time("20:26:00")),
            holding("text", text("unknown")),
        ],
    )
    .await;
    keeps(&svc, &ehr, &format!("{INNER} > '10:30'"), &["late", "text"]).await;
    keeps(&svc, &ehr, &format!("{WHOLE} > '10:30'"), &["late"]).await;
    // A time is unknown to a date, and its text is another than the date's.
    keeps(&svc, &ehr, &format!("{INNER} != '2026-06-01'"), &["text"]).await;
    let not_the_text = format!("NOT {INNER} LIKE '2026-06-01'");
    keeps(&svc, &ehr, &not_the_text, &["early", "late", "text"]).await;
}

/// The first `count` of the days 1 to 28 of every month from 1990 on.
pub(crate) fn dates(count: usize) -> Vec<String> {
    (1990..2100)
        .flat_map(|y| (1..=12).flat_map(move |m| (1..=28).map(move |d| (y, m, d))))
        .map(|(y, m, d)| format!("{y}-{m:02}-{d:02}"))
        .take(count)
        .collect()
}

/// A date-time equals the same instant at the farthest offsets either way and
/// in either format; a long list of dates finds each; and a string that names no
/// date is another text than a date's: AQL is silent, and the answer of the
/// earlier candidates stays.
#[tokio::test]
async fn an_instant_is_found_at_every_offset() {
    let (_db, svc) = crate::fixtures::service().await;
    let births: Vec<String> = (1930..=2010)
        .step_by(5)
        .map(|y| format!("{y}-06-01"))
        .collect();
    let mut stored = vec![
        holding("utc", date_time("2026-06-01T10:00:00Z")),
        holding("east", date_time("2026-06-02T00:00:00+14:00")),
        holding("west", date_time("2026-05-31T22:00:00-12:00")),
        holding("compact", date_time("20260602T000000+1400")),
        holding("comma", date_time("2026-06-01T10:00:00,0Z")),
        holding("other", date_time("2026-06-01T10:00:00+14:00")),
        holding("text", text("unknown")),
    ];
    for birth in &births {
        stored.push(holding("birth", data_value("DV_DATE", &json!(birth))));
    }
    let ehr = seeded(&svc, stored).await;
    let same = &["utc", "east", "west", "compact", "comma"][..];
    let listed = format!("{INNER} matches {{'{}'}}", births.join("', '"));
    // A thousand dates, and one more that is the instant of five values.
    let mut long = dates(1_000);
    long.push("2026-06-01T10:00:00Z".to_owned());
    let long = format!("{INNER} matches {{'{}'}}", long.join("', '"));
    let of_the_long = [same, &["birth"]].concat();
    let dated = [same, &["other", "birth"]].concat();
    let every_one: Vec<&str> = dated.iter().copied().chain(["text"]).collect();
    for (condition, want) in [
        (format!("{INNER} = '2026-06-01T10:00:00Z'"), same),
        (format!("{INNER} = '2026-06-02T00:00:00+14:00'"), same),
        (format!("{INNER} = '20260531T220000-1200'"), same),
        (format!("{WHOLE} = '2026-06-01T10Z'"), same),
        (format!("{INNER} != 'unknown'"), &dated),
        (format!("NOT {INNER} = 'unknown'"), &dated),
        (format!("{INNER} != 'known'"), &every_one),
        (format!("{WHOLE} != 'known'"), &[]),
        (
            format!("{INNER} != '2026-06-01T10:00:00Z'"),
            &["other", "birth", "text"],
        ),
        (listed.clone(), &["birth"]),
        (long, &of_the_long),
    ] {
        keeps(&svc, &ehr, &condition, want).await;
    }
    let every = everywhere(&svc, &format!("SELECT {INNER} {FROM} WHERE {listed}")).await;
    assert_eq!(first_cells(every), births.into_iter().collect());
}

/// Two whole values compare only where the RM calls them strictly comparable:
/// any other pair is unknown under every operator and under `NOT`.
#[tokio::test]
async fn two_whole_values_compare_only_where_the_rm_compares_them() {
    let (_db, svc) = crate::fixtures::service().await;
    let of = |magnitude: f64, units: &str| json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": units });
    let mut in_a_system = of(10.0, "mg");
    in_a_system["units_system"] = json!("http://example.org/units");
    // UCUM is the system a quantity has when it names none (RM `DV_QUANTITY.units_system`).
    let mut in_ucum = of(10.0, "mg");
    in_ucum["units_system"] = json!("http://unitsofmeasure.org");
    let proportion = |numerator: f64, denominator: f64, kind: u8| {
        json!({
            "_type": "DV_PROPORTION",
            "numerator": numerator,
            "denominator": denominator,
            "type": kind,
        })
    };
    let percent = |numerator: f64| proportion(numerator, 100.0, 2);
    let duration = |value: &str| data_value("DV_DURATION", &json!(value));
    let day = data_value("DV_DATE", &json!("2026-06-02"));
    let ehr = seeded(
        &svc,
        vec![
            pair("units", of(10.0, "mg"), of(9.0, "g")),
            pair("same_number", of(5.0, "mg"), of(5.0, "g")),
            pair("systems", in_a_system, of(9.0, "mg")),
            pair("ratio_percent", proportion(1.0, 2.0, 0), percent(40.0)),
            pair("duration_quantity", duration("P1D"), quantity(100.0)),
            pair("ordinal_count", ordinal(10), count(9)),
            pair("date_date_time", day, date_time("2026-06-01T10:00:00Z")),
            pair("milligrams", of(10.0, "mg"), of(9.0, "mg")),
            pair("ucum", in_ucum, of(9.0, "mg")),
            pair("percents", percent(50.0), percent(40.0)),
            pair("durations", duration("P2D"), duration("PT24H")),
            pair("ordinals", ordinal(10), ordinal(9)),
        ],
    )
    .await;
    let none = BTreeMap::new();
    let greater = &["milligrams", "ucum", "percents", "durations", "ordinals"][..];
    let magnitudes = format!("{WHOLE}/magnitude > {OTHER}/magnitude");
    for (condition, want) in [
        (format!("{WHOLE} > {OTHER}"), greater),
        (format!("{OTHER} < {WHOLE}"), greater),
        (format!("{WHOLE} != {OTHER}"), greater),
        (format!("NOT {WHOLE} <= {OTHER}"), greater),
        (format!("{WHOLE} = {OTHER}"), &[]),
        (format!("NOT {WHOLE} > {OTHER}"), &[]),
        // The magnitudes are numbers, which compare as such.
        (
            magnitudes.clone(),
            &["units", "systems", "milligrams", "ucum"],
        ),
        (
            format!("{magnitudes} AND {WHOLE}/units = {OTHER}/units"),
            &["systems", "milligrams", "ucum"],
        ),
        // A bare number has no unit.
        (
            format!("{WHOLE} >= 10 AND {WHOLE}/units = 'mg'"),
            &["units", "systems", "milligrams", "ucum"],
        ),
        // The `value` of a duration is a string and the whole one none: AQL is silent, and the
        // answer of the earlier candidates stays.
        (format!("{WHOLE} = 'P1D'"), &[]),
        (format!("{WHOLE} LIKE 'P1D'"), &["duration_quantity"]),
        (format!("{WHOLE}/value = 'P1D'"), &["duration_quantity"]),
    ] {
        let got = kept(&svc, &ehr, &condition, &none).await;
        assert_eq!(got, set(want), "{condition}");
    }
}

/// Commits a document of the template `template` for each of `values`, which its
/// one `ELEMENT` holds.
pub(crate) async fn of_a_template(svc: &FerroEhrService, template: &str, values: &[Value]) {
    let example = ckm_example(svc, template).await;
    let ehr = create_ehr(svc).await;
    for value in values {
        let mut body = example.clone();
        *body
            .pointer_mut("/content/0/data/events/0/data/items/0/value")
            .expect("the example holds the element of its template") = value.clone();
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .unwrap_or_else(|e| panic!("commit {value} of {template}: {e:?}"));
    }
}

/// Documents of templates that hold a time or a date-time at one path answer as
/// hand-made ones do, beside a text that looks like a date.
#[tokio::test]
async fn documents_of_a_template_compare_by_the_class_it_gives() {
    let (_db, svc) = crate::fixtures::service().await;
    let each = |class: &str, texts: &[&str]| -> Vec<Value> {
        texts
            .iter()
            .map(|written| data_value(class, &json!(written)))
            .collect()
    };
    let times = each("DV_TIME", &["104500", "10:45:00+02:00", "1030", "10"]);
    of_a_template(&svc, "../dv_time_open", &times).await;
    let same = [
        "2026-06-01T10:00:00Z",
        "2026-06-02T00:00:00+14:00",
        "20260531T220000-1200",
    ];
    let instants = each(
        "DV_DATE_TIME",
        &[&same[..], &["2026-06-01T10:30:00Z"]].concat(),
    );
    of_a_template(&svc, "../dv_date_time_open", &instants).await;
    let odd = holding("odd", text("20260601 12345678901234567890"));
    seeded(&svc, vec![odd]).await;
    for (test, want) in [
        ("= '104500'", &["104500"][..]),
        ("= '08:45:00Z'", &["10:45:00+02:00"]),
        ("= '10:30'", &["1030"]),
        ("= '10:00:00'", &["10"]),
        ("= '2026-06-01T10:00:00Z'", &same),
    ] {
        let aql = format!("SELECT {INNER} {FROM} WHERE {INNER} {test}");
        assert_eq!(
            first_cells(everywhere(&svc, &aql).await),
            set(want),
            "{aql}"
        );
    }
}

/// In a document of the vital-signs template the systolic pressure compares with
/// the diastolic one, and the weight in kg with the height in cm by magnitude
/// alone.
#[tokio::test]
async fn a_vital_signs_document_compares_values_of_one_unit() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut body = ckm_example(&svc, "vital-signs").await;
    let measured = [
        ("openEHR-EHR-OBSERVATION.blood_pressure.v2", "at0004", 120.0),
        ("openEHR-EHR-OBSERVATION.blood_pressure.v2", "at0005", 80.0),
        ("openEHR-EHR-OBSERVATION.body_weight.v2", "at0004", 90.0),
        ("openEHR-EHR-OBSERVATION.height.v2", "at0004", 80.0),
    ];
    let mut given = 0;
    for entry in body["content"].as_array_mut().expect("the content") {
        let archetype = entry["archetype_node_id"].clone();
        for item in entry["data"]["events"][0]["data"]["items"]
            .as_array_mut()
            .expect("the items")
        {
            for (of, at, magnitude) in measured {
                if archetype == json!(of) && item["archetype_node_id"] == json!(at) {
                    item["value"]["magnitude"] = json!(magnitude);
                    given += 1;
                }
            }
        }
    }
    assert_eq!(given, 4, "the example holds the four measurements");
    let ehr = seeded(&svc, vec![body]).await;
    let pressure = "o/data[at0001]/events[at0006]/data[at0003]";
    let systolic = format!("{pressure}/items[at0004]/value");
    let diastolic = format!("{pressure}/items[at0005]/value");
    let weight = "w/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value";
    let height = "h/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";
    let one = "OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]";
    let two = "(OBSERVATION w[openEHR-EHR-OBSERVATION.body_weight.v2] \
               AND OBSERVATION h[openEHR-EHR-OBSERVATION.height.v2])";
    for (from, condition, found) in [
        (one, format!("{systolic} > {diastolic}"), 1),
        (one, format!("{systolic} <= {diastolic}"), 0),
        (two, format!("{weight} > {height}"), 0),
        (two, format!("NOT {weight} > {height}"), 0),
        (two, format!("{weight}/magnitude > {height}/magnitude"), 1),
    ] {
        let aql = format!(
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS {from} \
             WHERE {condition}"
        );
        let got = rows(&svc, &ehr, &aql, &BTreeMap::new()).await;
        assert_eq!(got.len(), found, "{aql}");
    }
}
