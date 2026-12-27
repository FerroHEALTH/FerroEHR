// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Nothing a FLAT document gives is passed over, and nothing it leaves out is
//! made up: each case adds keys to a valid document and names the key the
//! refusal has to carry (`simplified_formats` master04 §Validation, the
//! master05 tables and the master06 `ctx/` keys).
#![expect(clippy::panic, reason = "test fixture plumbing")]

use openehr_its::opt14;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat, flat_to_structured,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Map, Value, json};

const TEMPLATE: &str = "../../docs/specs/openehr/CNF/tests/platform/robot/_resources/\
                        test_data_sets/valid_templates/all_types/Test_all_types.opt";
const NOW: &str = "2024-01-01T00:00:00Z";
const ENTRY: &str = "test_all_types/test_all_types:0";
/// A value no refusal may repeat.
const SECRET: &str = "synthetic-secret";

fn template() -> WebTemplate {
    let xml = std::fs::read_to_string(TEMPLATE).unwrap_or_else(|e| panic!("read: {e}"));
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse: {e}"));
    build_web_template(&opt).unwrap_or_else(|e| panic!("web template: {e}"))
}

/// A document with one quantity, and `pairs` below the entry (`ctx/` keys as
/// they are).
fn document(pairs: &[(&str, Value)]) -> Map<String, Value> {
    let mut doc = Map::new();
    for (key, value) in [
        ("ctx/language", json!("en")),
        ("ctx/territory", json!("US")),
        ("ctx/composer_name", json!("CNF Composer")),
    ] {
        doc.insert(key.to_owned(), value);
    }
    doc.insert(format!("{ENTRY}/quantity|magnitude"), json!(5.5));
    doc.insert(format!("{ENTRY}/quantity|units"), json!("mg"));
    for (key, value) in pairs {
        let key = if key.starts_with("ctx/") {
            (*key).to_owned()
        } else {
            format!("{ENTRY}/{key}")
        };
        doc.insert(key, value.clone());
    }
    doc
}

/// Asserts that both formats refuse the document, naming `key` and no value.
fn refused(wt: &WebTemplate, pairs: &[(&str, Value)], key: &str) {
    let doc = document(pairs);
    let structured = flat_to_structured(&doc).unwrap_or_else(|e| panic!("{key}: {e}"));
    for built in [
        composition_from_flat(&doc, wt, NOW),
        composition_from_structured(&structured, wt, NOW),
    ] {
        match built {
            Ok(_) => panic!("{pairs:?} is accepted, and {key} is passed over"),
            Err(e) => {
                let said = e.to_string();
                assert!(said.contains(key), "{key} is not named: {said}");
                assert!(!said.contains(SECRET), "the value is repeated: {said}");
            }
        }
    }
}

#[test]
fn a_value_beside_the_parts_of_a_quantity_is_refused() {
    refused(&template(), &[("quantity", json!(SECRET))], "quantity");
}

#[test]
fn a_sub_path_no_table_has_is_refused() {
    let wt = template();
    refused(&wt, &[("quantity/note", json!(SECRET))], "quantity/note");
    refused(
        &wt,
        &[
            ("quantity/_normal_range/lower|magnitude", json!(1)),
            ("quantity/_normal_range/lower|units", json!("mg")),
            ("quantity/_normal_range/lower|text", json!(SECRET)),
        ],
        "|text",
    );
}

#[test]
fn a_limit_whose_parts_form_no_value_is_refused() {
    refused(
        &template(),
        &[("quantity/_normal_range/lower|units", json!("mg"))],
        "quantity/_normal_range/lower",
    );
}

#[test]
fn a_second_occurrence_of_what_occurs_once_is_refused() {
    refused(
        &template(),
        &[
            ("quantity/_normal_range:0/upper|magnitude", json!(9)),
            ("quantity/_normal_range:0/upper|units", json!("mg")),
            ("quantity/_normal_range:1/upper|magnitude", json!(8)),
            ("quantity/_normal_range:1/upper|units", json!("mg")),
        ],
        "quantity/_normal_range:1",
    );
}

#[test]
fn a_range_without_a_limit_is_unbounded_there() {
    let doc = document(&[
        ("quantity/_normal_range/upper|magnitude", json!(9)),
        ("quantity/_normal_range/upper|units", json!("mg")),
    ]);
    let wt = template();
    let built = composition_from_flat(&doc, &wt, NOW).unwrap();
    let text = built.to_string();
    assert!(text.contains(r#""lower_unbounded":true"#), "{text}");
    assert!(text.contains(r#""upper_unbounded":false"#), "{text}");
    let back = composition_to_flat(&built, &wt).unwrap();
    assert_eq!(
        composition_from_flat(&back, &wt, NOW).unwrap(),
        built,
        "the range reads back as it was"
    );
}

#[test]
fn a_code_without_its_terminology_is_refused() {
    let wt = template();
    refused(
        &wt,
        &[
            ("_link:0|type", json!("t")),
            ("_link:0|meaning", json!("m")),
            ("_link:0|target", json!("ehr://x")),
            ("subject|name", json!("n")),
            ("subject/relationship|code", json!(SECRET)),
            ("subject/relationship|value", json!("mother")),
        ],
        "subject/relationship|terminology",
    );
}

#[test]
fn a_null_flavour_takes_its_rubric_from_the_openehr_group() {
    let wt = template();
    let mut doc = document(&[("quantity/_null_flavour|code", json!("271"))]);
    doc.remove(&format!("{ENTRY}/quantity|magnitude"));
    doc.remove(&format!("{ENTRY}/quantity|units"));
    let text = composition_from_flat(&doc, &wt, NOW).unwrap().to_string();
    assert!(text.contains("no information"), "{text}");
    refused(
        &wt,
        &[("quantity/_null_flavour|code", json!(SECRET))],
        "quantity/_null_flavour",
    );
}

#[test]
fn a_participation_that_names_nobody_is_refused() {
    let wt = template();
    refused(
        &wt,
        &[("_other_participation:0|function", json!("witness"))],
        "_other_participation:0|name",
    );
    refused(
        &wt,
        &[("ctx/participation_function:0", json!("witness"))],
        "ctx/participation_name:0",
    );
}

#[test]
fn a_participation_keeps_no_identifier_key_it_cannot_read() {
    refused(
        &template(),
        &[
            ("_other_participation:0|function", json!("witness")),
            ("_other_participation:0|name", json!("n")),
            ("_other_participation:0|identifiers_code:0", json!(SECRET)),
        ],
        "identifiers_code:0",
    );
}

#[test]
fn a_ctx_key_with_a_part_no_text_gives_it_is_refused() {
    let wt = template();
    for (key, value) in [
        ("ctx/setting|code", json!(SECRET)),
        ("ctx/time|value", json!(SECRET)),
        ("ctx/health_care_facility|address", json!(SECRET)),
        ("ctx/work_flow_id|scheme", json!(SECRET)),
        ("ctx/location:1", json!(SECRET)),
    ] {
        let name = key.split(['|', ':']).next().unwrap();
        refused(&wt, &[(key, value)], name);
    }
}

#[test]
fn a_ctx_code_its_group_does_not_have_is_refused() {
    refused(
        &template(),
        &[("ctx/setting", json!(SECRET))],
        "ctx/setting",
    );
}

#[test]
fn a_name_beside_composer_self_is_refused() {
    refused(
        &template(),
        &[("ctx/composer_self", json!(true))],
        "ctx/composer_name",
    );
}

/// The first instant of 1970 is a time like any other, and is stored as sent.
#[test]
fn a_time_at_the_epoch_is_kept() {
    let doc = document(&[("history_origin", json!("1970-01-01T00:00:00Z"))]);
    let text = composition_from_flat(&doc, &template(), NOW)
        .unwrap()
        .to_string();
    assert!(text.contains("1970-01-01T00:00:00Z"), "{text}");
}

/// master05 §`EVENT_CONTEXT`, `/setting`: a setting `ctx/setting` cannot carry,
/// here one with its rubric in another language, is written on its path and
/// reads back as it is stored. A code of the openEHR group is no external one,
/// so it needs no `|terminology` (master05 §`DV_CODED_TEXT`).
#[test]
fn a_setting_with_another_rubric_reads_back() {
    let wt = template();
    let mut doc = document(&[]);
    let setting = "test_all_types/context/setting";
    doc.insert(format!("{setting}|code"), json!("225"));
    doc.insert(format!("{setting}|value"), json!("hogar"));
    let built = composition_from_flat(&doc, &wt, NOW).unwrap_or_else(|e| panic!("{e}"));
    let stored = &built["context"]["setting"];
    assert_eq!(stored["value"], json!("hogar"));
    assert_eq!(
        stored["defining_code"]["terminology_id"]["value"],
        json!("openehr")
    );

    let flat = composition_to_flat(&built, &wt).unwrap_or_else(|e| panic!("{e}"));
    assert!(!flat.contains_key("ctx/setting"), "one form alone");
    assert_eq!(flat[&format!("{setting}|value")], json!("hogar"));
    let again = composition_from_flat(&flat, &wt, NOW).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(again["context"]["setting"], *stored);
}
