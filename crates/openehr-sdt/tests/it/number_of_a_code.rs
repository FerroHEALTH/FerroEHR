// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! An ordinal or scale value named by its `|code` alone needs its number:
//! `|ordinal` "may be left out if symbol is defined in template" (ITS-REST
//! `simplified_formats/master05-rm_mapping.adoc` §`DV_ORDINAL`). A template that
//! lists the codes and the numbers without pairing them defines no symbol, so
//! the document is refused with the key it lacks, and never read as a
//! `DV_CODED_TEXT`.
//!
//! Carriers: `corpus/templates/scale_list.opt`, `ordinal_open.opt` and the open
//! intervals of both classes.

use openehr_its::opt14;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, flat_to_structured,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Map, Value, json};

const NOW: &str = "2026-12-23T10:00:00Z";
const LEAF: &str = "minimal/minimal:0/value";

/// The Web Template of the corpus template `name`.
fn web_template(name: &str) -> WebTemplate {
    let path = format!(
        "{}/../../corpus/templates/{name}.opt",
        env!("CARGO_MANIFEST_DIR")
    );
    let xml = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read: {e}"));
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse: {e}"));
    build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"))
}

/// A FLAT document with `suffixes` on the leaf, each its key after the leaf
/// and its value.
fn document(suffixes: &[(&str, Value)]) -> Map<String, Value> {
    let mut document = Map::new();
    for (key, value) in [
        ("ctx/language", "en"),
        ("ctx/territory", "NL"),
        ("ctx/composer_name", "Dr. Ada Synthetic"),
    ] {
        document.insert(key.to_owned(), json!(value));
    }
    for (suffix, value) in suffixes {
        document.insert(format!("{LEAF}{suffix}"), value.clone());
    }
    document
}

/// The answers of the FLAT and the STRUCTURED reader to `document`.
fn read(document: &Map<String, Value>, wt: &WebTemplate) -> [Result<Value, FlatError>; 2] {
    let structured =
        flat_to_structured(document).unwrap_or_else(|e| panic!("no STRUCTURED form: {e}"));
    [
        composition_from_flat(document, wt, NOW),
        composition_from_structured(&structured, wt, NOW),
    ]
}

/// The first value of the class `class` in `composition`.
fn value_of<'a>(composition: &'a Value, class: &str) -> Option<&'a Value> {
    if composition["_type"] == class && composition.get("symbol").is_some() {
        return Some(composition);
    }
    match composition {
        Value::Object(members) => members.values().find_map(|value| value_of(value, class)),
        Value::Array(items) => items.iter().find_map(|value| value_of(value, class)),
        _ => None,
    }
}

/// Asserts both readers refuse `document` for want of `key`, which the
/// STRUCTURED one writes with the index of every list.
#[track_caller]
fn lacks(document: &Map<String, Value>, wt: &WebTemplate, key: &str) {
    for answer in read(document, wt) {
        match answer {
            Err(FlatError::MissingRequiredSuffix { key: missing }) => {
                assert_eq!(
                    missing.replace(":0", ""),
                    key.replace(":0", ""),
                    "another key is asked for"
                );
            }
            other => panic!("{key} must be asked for: {other:?}"),
        }
    }
}

/// Each class with its number's suffix, a template of a leaf of it that pairs
/// no code with a number, and one of an interval of it.
const CLASSES: [(&str, &str, &str, &str); 2] = [
    ("DV_SCALE", "scale", "scale_list", "interval_scale_open"),
    (
        "DV_ORDINAL",
        "ordinal",
        "ordinal_open",
        "interval_ordinal_open",
    ),
];

#[test]
fn a_code_whose_number_nobody_gives_is_refused() {
    for (_, suffix, leaf, _) in CLASSES {
        let wt = web_template(leaf);
        let key = format!("{LEAF}|{suffix}");
        lacks(&document(&[("|code", json!("at0005"))]), &wt, &key);
        let labelled = [("|code", json!("at0005")), ("|value", json!("a label"))];
        lacks(&document(&labelled), &wt, &key);
    }
}

#[test]
fn a_limit_of_a_range_needs_its_number_too() {
    for (_, suffix, leaf, interval) in CLASSES {
        let key = format!("{LEAF}/lower|{suffix}");
        let alone = [("/lower|code", json!("at0005"))];
        lacks(&document(&alone), &web_template(interval), &key);
        let wt = web_template(leaf);
        let number = format!("|{suffix}");
        let given = [("|code", json!("at0005")), (number.as_str(), json!(1))];
        for (family, limit) in [
            ("_normal_range", "/_normal_range/lower"),
            (
                "_other_reference_ranges",
                "/_other_reference_ranges:0/upper",
            ),
        ] {
            let code = format!("{limit}|code");
            let mut suffixes = given.to_vec();
            suffixes.push((code.as_str(), json!("at0006")));
            let bound = limit.rsplit('/').next().unwrap_or_default();
            let key = format!("{LEAF}/{family}/{bound}|{suffix}");
            lacks(&document(&suffixes), &wt, &key);
        }
    }
}

#[test]
fn a_code_beside_its_number_is_read_as_its_class() {
    for (class, suffix, leaf, _) in CLASSES {
        let wt = web_template(leaf);
        let number = format!("|{suffix}");
        let given = [("|code", json!("at0006")), (number.as_str(), json!(2))];
        for answer in read(&document(&given), &wt) {
            let composition = answer.unwrap_or_else(|e| panic!("{class}: {e}"));
            let value = value_of(&composition, class)
                .unwrap_or_else(|| panic!("no {class}: {composition:#}"));
            assert_eq!(value["value"].as_f64(), Some(2.0), "{value}");
            assert_eq!(value["symbol"]["defining_code"]["code_string"], "at0006");
        }
    }
}
