// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! Constraints of an OPT 1.4 on the attributes of a data value itself.
//!
//! A `DV_QUANTITY` is constrained by a `C_DV_QUANTITY` or, like any class, attribute by
//! attribute (ADL 1.4 `master05-cadl.adoc`; AOM 1.4 `c_string.adoc`, `c_real.adoc`,
//! `c_integer.adoc`).

use openehr_its::opt14;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

const PRESSURE: &str = include_str!("../../../../corpus/templates/blood_pressure.opt");
const DURATION: &str = include_str!("../../../../corpus/templates/dt_duration_c_duration.opt");
const COUNT: &str = include_str!("../../../../corpus/templates/count_range.opt");
const UNITS: &str =
    "<item xsi:type=\"C_STRING\"><list>mm[Hg]</list><list_open>false</list_open></item>";

/// An attribute with one value, a primitive of `kind` that `item` constrains.
fn attribute(name: &str, kind: &str, item: &str) -> String {
    let once = "<lower_included>true</lower_included><upper_included>true</upper_included>\
                <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
                <lower>1</lower><upper>1</upper>";
    format!(
        "<attributes xsi:type=\"C_SINGLE_ATTRIBUTE\"><rm_attribute_name>{name}</rm_attribute_name>\
         <existence>{once}</existence><children xsi:type=\"C_PRIMITIVE_OBJECT\">\
         <rm_type_name>{kind}</rm_type_name><occurrences>{once}</occurrences><node_id />\
         {item}</children></attributes>"
    )
}

/// The first value of the RM type `rm_type` below `node`.
fn first<'a>(node: &'a mut Value, rm_type: &str) -> Option<&'a mut Value> {
    if node.get("_type").and_then(Value::as_str) == Some(rm_type) {
        return Some(node);
    }
    match node {
        Value::Object(members) => members.values_mut().find_map(|held| first(held, rm_type)),
        Value::Array(items) => items.iter_mut().find_map(|held| first(held, rm_type)),
        _ => None,
    }
}

/// What the template `source` finds in its example with `value` as the first value of its
/// type.
fn found(source: &str, value: &Value) -> Vec<ValidationKind> {
    let opt = opt14::from_xml(source).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let mut record = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    let rm_type = value.get("_type").and_then(Value::as_str);
    let held = rm_type.and_then(|rm_type| first(&mut record, rm_type));
    *held.unwrap_or_else(|| panic!("the example holds such a value")) = value.clone();
    let found = validate_archetype_conformance(&record, &wt);
    found.into_iter().map(|m| m.kind).collect()
}

fn pressure(magnitude: f64, units: &str) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": units })
}

/// The units a `C_STRING` lists are the only ones.
#[test]
fn units_outside_a_list_are_refused() {
    assert_eq!(found(PRESSURE, &pressure(120.0, "mm[Hg]")), []);
    assert_eq!(
        found(PRESSURE, &pressure(120.0, "kPa")),
        [ValidationKind::CodedValue]
    );
}

/// An open list is "not considered exhaustive" (AOM 1.4 `c_string.adoc`, `list_open`).
#[test]
fn units_beside_an_open_list_are_accepted() {
    let open = UNITS.replace("false", "true");
    let source = PRESSURE.replace(UNITS, &open);
    assert_eq!(found(&source, &pressure(16.0, "kPa")), []);
}

/// Units under a pattern have to match it.
#[test]
fn units_that_miss_a_pattern_are_refused() {
    let pattern = "<item xsi:type=\"C_STRING\"><pattern>mm.*</pattern></item>";
    let source = PRESSURE.replace(UNITS, pattern);
    assert_eq!(found(&source, &pressure(120.0, "mm[Hg]")), []);
    assert_eq!(
        found(&source, &pressure(16.0, "kPa")),
        [ValidationKind::PatternError]
    );
}

/// The magnitude and the precision are held to their ranges.
#[test]
fn a_magnitude_or_a_precision_outside_its_range_is_refused() {
    let range = |lower: &str, upper: &str| {
        format!(
            "<range><lower_included>true</lower_included><upper_included>false</upper_included>\
             <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
             <lower>{lower}</lower><upper>{upper}</upper></range>"
        )
    };
    let real = format!("<item xsi:type=\"C_REAL\">{}</item>", range("0", "1000"));
    let whole = format!("<item xsi:type=\"C_INTEGER\">{}</item>", range("0", "2"));
    let units = attribute("units", "STRING", UNITS);
    assert!(PRESSURE.contains(&units), "the fixture constrains units");
    let source = PRESSURE.replace(
        &units,
        &format!(
            "{units}{}{}",
            attribute("magnitude", "REAL", &real),
            attribute("precision", "INTEGER", &whole)
        ),
    );
    assert_eq!(found(&source, &pressure(999.5, "mm[Hg]")), []);
    for magnitude in [-1.0, 1000.0] {
        let kinds = found(&source, &pressure(magnitude, "mm[Hg]"));
        assert_eq!(kinds, [ValidationKind::RangeError], "{magnitude}");
    }
    let mut precise = pressure(120.0, "mm[Hg]");
    precise["precision"] = json!(1);
    assert_eq!(found(&source, &precise), []);
    precise["precision"] = json!(2);
    assert_eq!(found(&source, &precise), [ValidationKind::RangeError]);
}

/// A limit that is not included is no value of a whole number (AOM 1.4 `c_integer.adoc`,
/// `range`).
#[test]
fn a_count_at_a_limit_that_is_left_out_is_refused() {
    let count = |magnitude: i64| json!({ "_type": "DV_COUNT", "magnitude": magnitude });
    let limits = "<range><lower_included>true</lower_included>\
                  <upper_included>true</upper_included>";
    assert!(COUNT.contains(limits), "the fixture includes both limits");
    let left_out = COUNT.replace(limits, &limits.replace("true", "false"));
    for (source, magnitude, expected) in [
        (COUNT, 10, &[][..]),
        (COUNT, 20, &[]),
        (&left_out, 11, &[]),
        (&left_out, 19, &[]),
        (&left_out, 10, &[ValidationKind::RangeError]),
        (&left_out, 20, &[ValidationKind::RangeError]),
    ] {
        assert_eq!(found(source, &count(magnitude)), expected, "{magnitude}");
    }
}

/// A minus sign counts: "'-P3M', an age of 'minus 3 months'" (BASE
/// `master06-time_types.adoc`).
#[test]
fn a_negative_duration_is_held_to_its_range() {
    let item = "<item xsi:type=\"C_DURATION\">";
    let (before, after) = DURATION
        .split_once(item)
        .unwrap_or_else(|| panic!("the fixture constrains a duration"));
    let (_, after) = after
        .split_once("</item>")
        .unwrap_or_else(|| panic!("the fixture closes its item"));
    let ranged = |lower: &str, upper: &str| {
        format!(
            "{before}{item}<range><lower_included>true</lower_included>\
             <upper_included>true</upper_included><lower_unbounded>false</lower_unbounded>\
             <upper_unbounded>false</upper_unbounded><lower>{lower}</lower>\
             <upper>{upper}</upper></range></item>{after}"
        )
    };
    let refused = &[ValidationKind::RangeError][..];
    for (lower, upper, value, expected) in [
        ("P0D", "P10Y", "P1Y", &[][..]),
        ("P0D", "P10Y", "P0D", &[]),
        ("P0D", "P10Y", "-P1Y", refused),
        ("-P1Y", "P10Y", "-P3M", &[]),
        ("-P1Y", "P10Y", "P1D", &[]),
        ("-P1Y", "P10Y", "-P2Y", refused),
    ] {
        let value = json!({ "_type": "DV_DURATION", "value": value });
        let found = found(&ranged(lower, upper), &value);
        assert_eq!(found, expected, "{value} in {lower}..{upper}");
    }
}
