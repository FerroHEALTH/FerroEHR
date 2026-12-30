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
use openehr_sdt::rm_instance::{ValidationKind, ValidationMessage};
use serde_json::{Value, json};

use crate::common::first;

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

/// What the template `source` finds in its example with `value` as the first value of its
/// type; the example itself has to be right.
fn findings(source: &str, value: &Value) -> Vec<ValidationMessage> {
    let opt = opt14::from_xml(source).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let mut record = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    let own = validate_archetype_conformance(&record, &wt);
    assert!(own.is_empty(), "the example is refused: {own:?}");
    let rm_type = value.get("_type").and_then(Value::as_str);
    let content = record.pointer_mut("/content");
    let held = content
        .zip(rm_type)
        .and_then(|(content, rm_type)| first(content, rm_type));
    *held.unwrap_or_else(|| panic!("the example holds such a value")) = value.clone();
    validate_archetype_conformance(&record, &wt)
}

/// The kinds of [`findings`].
fn found(source: &str, value: &Value) -> Vec<ValidationKind> {
    let found = findings(source, value);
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

/// The refusal names what the template allows.
#[test]
fn a_refusal_names_the_units() {
    let found = findings(PRESSURE, &pressure(16.0, "kPa"));
    let named = |m: &ValidationMessage| m.message.contains("'kPa'") && m.message.contains("mm[Hg]");
    assert!(found.iter().all(named), "{found:?}");
}

/// The objects of an attribute of one value are alternatives (AOM 1.4 `c_attribute.adoc`,
/// `children`).
#[test]
fn a_value_that_meets_one_of_two_objects_is_accepted() {
    let object = |kind: &str, item: &str| {
        format!(
            "<children xsi:type=\"C_PRIMITIVE_OBJECT\"><rm_type_name>{kind}</rm_type_name>\
             <occurrences><lower_included>true</lower_included><upper_included>true</upper_included>\
             <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
             <lower>1</lower><upper>1</upper></occurrences><node_id />{item}</children>"
        )
    };
    let two = |name: &str, kind: &str, one: &str, other: &str| {
        let second = format!("{}</attributes>", object(kind, other));
        attribute(name, kind, one).replace("</attributes>", &second)
    };
    let real = |lower: u32, upper: u32| {
        format!(
            "<item xsi:type=\"C_REAL\"><range><lower_unbounded>false</lower_unbounded>\
             <upper_unbounded>false</upper_unbounded><lower>{lower}</lower>\
             <upper>{upper}</upper></range></item>"
        )
    };
    let units = attribute("units", "STRING", UNITS);
    let pattern = "<item xsi:type=\"C_STRING\"><pattern>k.*</pattern></item>";
    let both = format!(
        "{}{}",
        two("units", "STRING", UNITS, pattern),
        two("magnitude", "REAL", &real(0, 10), &real(20, 30))
    );
    let source = PRESSURE.replace(&units, &both);
    for (magnitude, units, expected) in [
        (5.0, "mm[Hg]", &[][..]),
        (25.0, "kPa", &[]),
        (15.0, "kPa", &[ValidationKind::RangeError]),
        (5.0, "Pa", &[ValidationKind::PatternError]),
    ] {
        let kinds = found(&source, &pressure(magnitude, units));
        assert_eq!(kinds, expected, "{magnitude} {units}");
    }
}

/// `is_integral`, and a precision "of the `numerator` and `denominator`" (RM
/// `dv_proportion.adoc`), in place of the constraints of a quantity.
#[test]
fn a_proportion_is_held_to_its_precision_and_to_whole_numbers() {
    let whole = "<item xsi:type=\"C_BOOLEAN\"><true_valid>true</true_valid>\
                 <false_valid>false</false_valid></item>";
    let precise = "<item xsi:type=\"C_INTEGER\"><range><lower_unbounded>false</lower_unbounded>\
                   <upper_unbounded>false</upper_unbounded><lower>1</lower><upper>2</upper>\
                   </range></item>";
    let units = attribute("units", "STRING", UNITS);
    let source = |attribute: &str| {
        let source = PRESSURE.replace(&units, attribute);
        source.replace(
            "<rm_type_name>DV_QUANTITY</rm_type_name>",
            "<rm_type_name>DV_PROPORTION</rm_type_name>",
        )
    };
    let proportion = |numerator: f64, precision: Option<i64>| {
        let mut value = json!({
            "_type": "DV_PROPORTION", "numerator": numerator, "denominator": 4.0, "type": 0
        });
        if let Some(precision) = precision {
            value["precision"] = json!(precision);
        }
        value
    };
    let refused = &[ValidationKind::RangeError][..];
    let precise = source(&attribute("precision", "INTEGER", precise));
    for (precision, expected) in [(None, &[][..]), (Some(1), &[]), (Some(0), refused)] {
        let kinds = found(&precise, &proportion(1.0, precision));
        assert_eq!(kinds, expected, "{precision:?}");
    }
    let whole = source(&attribute("is_integral", "BOOLEAN", whole));
    assert_eq!(found(&whole, &proportion(3.0, None)), []);
    assert_eq!(found(&whole, &proportion(1.5, None)), refused);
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

/// Two objects on a duration are alternatives, each with its own pattern and range (AOM 1.4
/// `c_attribute.adoc`, `children`).
#[test]
fn a_duration_meets_one_whole_of_two_objects() {
    let start = DURATION
        .split_once("<item xsi:type=\"C_DURATION\">")
        .and_then(|(before, _)| before.rfind("<children xsi:type=\"C_PRIMITIVE_OBJECT\">"))
        .unwrap_or_else(|| panic!("the fixture constrains a duration"));
    let (before, rest) = DURATION.split_at(start);
    let (object, after) = rest
        .split_once("</children>")
        .unwrap_or_else(|| panic!("the fixture closes its object"));
    let (head, _) = object
        .split_once("<item")
        .unwrap_or_else(|| panic!("the object has an item"));
    let with = |item: &str| format!("{head}<item xsi:type=\"C_DURATION\">{item}</item></children>");
    let range = "<range><lower_included>true</lower_included>\
                 <upper_included>true</upper_included><lower_unbounded>false</lower_unbounded>\
                 <upper_unbounded>false</upper_unbounded><lower>P0D</lower><upper>P10D</upper>\
                 </range>";
    let patterned = with("<pattern>PYM</pattern>");
    let source = format!("{before}{patterned}{}{after}", with(range));
    for (value, expected) in [
        ("P2Y", &[][..]),
        ("P1M", &[]),
        ("P5D", &[]),
        ("P11D", &[ValidationKind::RangeError]),
        ("-P1D", &[ValidationKind::RangeError]),
    ] {
        let record = json!({ "_type": "DV_DURATION", "value": value });
        assert_eq!(found(&source, &record), expected, "{value}");
    }
}

/// A closed list on the `value` of a coded text "constrains the runtime value" (ADL 1.4
/// `master05-cadl.adoc`, List of Strings).
#[test]
fn a_coded_text_outside_the_list_of_its_value_is_refused() {
    let units = attribute("units", "STRING", UNITS);
    let source = |list_open: bool| {
        let item = format!(
            "<item xsi:type=\"C_STRING\"><list>Sitting</list><list>Lying</list>\
             <list_open>{list_open}</list_open></item>"
        );
        let source = PRESSURE.replace(&units, &attribute("value", "STRING", &item));
        source.replace(
            "<rm_type_name>DV_QUANTITY</rm_type_name>",
            "<rm_type_name>DV_CODED_TEXT</rm_type_name>",
        )
    };
    let position = |value: &str| {
        json!({
            "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": {
                "_type": "CODE_PHRASE", "code_string": "33586001",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "SNOMED-CT" }
            }
        })
    };
    assert_eq!(found(&source(false), &position("Lying")), []);
    assert_eq!(
        found(&source(false), &position("Standing")),
        [ValidationKind::CodedValue]
    );
    assert_eq!(found(&source(true), &position("Standing")), []);
}
