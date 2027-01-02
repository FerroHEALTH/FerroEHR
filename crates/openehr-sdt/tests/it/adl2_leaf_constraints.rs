// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Constraints of an ADL 2 template on the attributes of a data value itself (AM
//! `ADL2/master04.5-cadl_primitive_types.adoc`; AOM2 `c_string.adoc`, `c_real.adoc`).

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Value, json};

use crate::common::first;

const SETUP: &str = include_str!(
    "../../../../corpus/veredictum/adl2-content/_setup/content_templates_adl2.arazzo.yaml"
);

/// The template of one open `DV_DATE` with `leaf` in its place.
fn template(leaf: &str) -> WebTemplate {
    let setup: Value =
        serde_norway::from_str(SETUP).unwrap_or_else(|e| panic!("the setup is YAML: {e}"));
    let source = setup
        .pointer("/workflows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|workflow| {
            workflow.pointer("/workflowId").and_then(Value::as_str)
                == Some("upload_template-adl2_dv_date_open")
        })
        .and_then(|workflow| workflow.pointer("/steps/0/requestBody/payload")?.as_str())
        .unwrap_or_else(|| panic!("the setup holds the template"));
    assert!(source.contains("DV_DATE[id6]"), "the template has the leaf");
    let source = source.replace("DV_DATE[id6]", leaf);
    let parsed = parse_artefact(&source, Dialect::Adl2);
    let Ok(Archetype::AuthoredArchetype(authored)) = parsed else {
        panic!("{leaf}: no authored archetype: {parsed:?}");
    };
    let AuthoredArchetype::OperationalTemplate(opt) = *authored else {
        panic!("{leaf}: no operational template");
    };
    build_web_template_v2_4(&opt, &[], MAX_TEMPLATE_BYTES)
        .unwrap_or_else(|e| panic!("build {leaf}: {e}"))
}

/// Holds the template with `leaf` to its own example, to `accepted` and to `refused` values.
fn holds(leaf: &str, accepted: &[Value], refused: &[Value]) {
    let wt = template(leaf);
    let example = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example of {leaf} builds: {e}"));
    let own = validate_archetype_conformance(&example, &wt);
    assert!(own.is_empty(), "{leaf}: its example is refused: {own:?}");
    let expected = accepted.iter().map(|value| (value, 0));
    for (value, count) in expected.chain(refused.iter().map(|value| (value, 1))) {
        let mut record = example.clone();
        let element = first(&mut record, "ELEMENT");
        element.unwrap_or_else(|| panic!("{leaf}: no such element"))["value"] = value.clone();
        let found = validate_archetype_conformance(&record, &wt);
        assert_eq!(found.len(), count, "{leaf} with {value}: {found:?}");
    }
}

fn value(rm_type: &str, value: &str) -> Value {
    json!({ "_type": rm_type, "value": value })
}

fn quantity(units: &str, precision: i64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": 5.0, "units": units, "precision": precision })
}

#[test]
fn units_meet_the_regex() {
    holds(
        "DV_QUANTITY[id6] matches { units matches {/mm.*/} }",
        &[quantity("mm[Hg]", 1)],
        &[quantity("kPa", 1)],
    );
    holds(
        "DV_QUANTITY[id6] matches { units matches {/kPa|mm.*/} }",
        &[quantity("mm[Hg]", 1), quantity("kPa", 1)],
        &[quantity("Pa", 1)],
    );
}

#[test]
fn a_precision_outside_its_range_is_refused() {
    holds(
        "DV_QUANTITY[id6] matches { precision matches {|0..2|} }",
        &[quantity("mm", 2)],
        &[quantity("mm", 3)],
    );
    let proportion = |precision: i64| {
        json!({
            "_type": "DV_PROPORTION", "numerator": 1.5, "denominator": 100.0, "type": 2,
            "precision": precision
        })
    };
    holds(
        "DV_PROPORTION[id6] matches { precision matches {|1..2|} }",
        &[proportion(1)],
        &[proportion(3)],
    );
}

#[test]
fn a_date_or_a_time_outside_its_range_is_refused() {
    holds(
        "DV_DATE[id6] matches { value matches {|2020-01-01..2021-01-01|} }",
        &[value("DV_DATE", "2020-06-01")],
        &[
            value("DV_DATE", "2019-12-31"),
            value("DV_DATE", "2021-01-02"),
        ],
    );
    holds(
        "DV_TIME[id6] matches { value matches {|08:00:00..17:00:00|} }",
        &[value("DV_TIME", "12:30:00")],
        &[value("DV_TIME", "17:00:01")],
    );
}

/// Each of `accepted` and `refused` as a value of `rm_type`.
pub(crate) fn holds_texts(rm_type: &str, constraint: &str, accepted: &[&str], refused: &[&str]) {
    let values =
        |texts: &[&str]| -> Vec<Value> { texts.iter().map(|text| value(rm_type, text)).collect() };
    holds(
        &format!("{rm_type}[id6] matches {{ value matches {{{constraint}}} }}"),
        &values(accepted),
        &values(refused),
    );
}

/// Zones are there "to ensure comparability" and "need not be identical" (AM
/// `ADL2/master04.5-cadl_primitive_types.adoc`). Without one, a value stands for every zone.
#[test]
fn a_date_time_is_compared_as_the_instant_it_names() {
    holds_texts(
        "DV_DATE_TIME",
        "|2004-05-20T00:00:00Z..2005-05-19T23:59:59Z|",
        &[
            "2005-05-20T00:30:00+01:00",
            "2004-05-19T23:30:00-01:00",
            "2005-05-20T10:00:00",
            "20040520T000000Z",
        ],
        &[
            "2004-05-20T00:30:00+01:00",
            "2005-05-19T23:30:00-01:00",
            "2005-05-21T00:00:00",
        ],
    );
}

/// The magnitude of a `DV_TIME` leaves its zone out and ADL 2 gives zones to its limits, so
/// times are compared in one zone only.
#[test]
fn a_time_is_compared_in_its_own_zone_only() {
    holds_texts(
        "DV_TIME",
        "|08:00:00..17:00:00|",
        &["17:00:00", "120000", "17:00", "18:00:00Z"],
        &["17:00:00.5", "17:01", "07:59:59"],
    );
}

/// `20200601` is a date as `2020-06-01` is (BASE `iso8601_date.adoc`).
#[test]
fn a_compact_date_is_compared_by_its_value() {
    holds_texts(
        "DV_DATE",
        "|2020-01-01..2020-12-31|",
        &["20200601", "20200101", "20201231"],
        &["20191231", "20210101"],
    );
}

/// A partial date is refused only when no day in it lies in the range.
#[test]
fn a_partial_date_is_refused_when_no_day_of_it_is_in_the_range() {
    let date = |constraint: &str, accepted: &[&str], refused: &[&str]| {
        holds_texts("DV_DATE", constraint, accepted, refused);
    };
    date(
        "|>2020-01-01|",
        &["2020-01", "2020"],
        &["2019-12", "2020-01-01"],
    );
    date("|>=2020-01-31|", &["2020-01", "2020"], &["2019-12"]);
    date("|>2020-01-31|", &["2020-02", "2020"], &["2020-01"]);
    date(
        "|2010-01-01..2020-01-01|",
        &["2020-01", "2020"],
        &["2020-02", "2021"],
    );
    date(
        "|2010-01-01..<2020-01-01|",
        &["2019-12", "2019"],
        &["2020-01", "2020"],
    );
}

#[test]
fn a_duration_outside_its_range_is_refused() {
    holds_texts(
        "DV_DURATION",
        "|P0D..P10Y|",
        &["P1Y", "P0D"],
        &["-P1Y", "P11Y"],
    );
}

/// Twelve months are a year (ISO 8601), and a mix of months and days is refused only beyond the
/// rounding of the averages of BASE `time_definitions.adoc`.
#[test]
fn a_duration_is_refused_only_when_it_is_certainly_outside() {
    let duration = |constraint: &str, accepted: &[&str], refused: &[&str]| {
        holds_texts("DV_DURATION", constraint, accepted, refused);
    };
    duration(
        "|>=P1Y|",
        &["P12M", "P365D", "P366D"],
        &["P11M", "P364D", "P52W", "-P1Y"],
    );
    duration(
        "|P0D..P1Y|",
        &["P12M", "P365D", "P366D"],
        &["P13M", "P367D"],
    );
    duration("|P1D..<P1Y|", &["P11M", "P364D"], &["P12M", "P1Y"]);
    duration("|P0D..P4Y|", &["P48M", "P1461D"], &["P49M", "P1462D"]);
    duration("|P0D..P1W|", &["P7D", "PT168H"], &["P8D", "PT168H1S"]);
}

#[test]
fn a_field_that_the_pattern_of_a_duration_leaves_out_is_refused() {
    holds(
        "DV_DURATION[id6] matches { value matches {PYM} }",
        &[value("DV_DURATION", "P1Y2M")],
        &[value("DV_DURATION", "P3D")],
    );
}

/// ADL 2 writes the fields of a pattern in small letters (`Pwd`, `PThm`; AM
/// `ADL2/master04.5-cadl_primitive_types.adoc`).
#[test]
fn a_pattern_in_small_letters_is_read_as_one_in_capitals() {
    holds_texts("DV_DURATION", "Pwd", &["P3W", "P2D"], &["P3Y", "PT1H"]);
    holds_texts("DV_DURATION", "PThm", &["PT3H", "PT5M"], &["P3M", "PT5S"]);
    holds_texts("DV_DURATION", "PYm", &["P2M", "P2Y"], &["P3D"]);
    holds_texts("DV_DATE", "yyyy-mm-xx", &["2020-06"], &["2020-06-01"]);
}

/// A zone after a pattern is `Z`, `+`, `-` or `±` with its fields, and is no part of the
/// seconds (AM `ADL2/master04.5-cadl_primitive_types.adoc`, the timezone table).
#[test]
fn a_zone_after_a_pattern_leaves_its_seconds_as_they_are() {
    let (with, without) = ("09:30:00+02", "09:30+02");
    holds_texts("DV_TIME", "hh:mm:XX±hh", &[without], &[with]);
    holds_texts(
        "DV_TIME",
        "hh:mm:??±hh:mm",
        &["09:30+02:00", "09:30:00+02:00"],
        &[],
    );
    holds_texts("DV_TIME", "hh:mm:ss±hh", &[with], &[without]);
    holds_texts(
        "DV_DATE_TIME",
        "yyyy-mm-ddThh:mm:XX±hh",
        &["2020-06-01T09:30+02"],
        &["2020-06-01T09:30:00+02"],
    );
}
