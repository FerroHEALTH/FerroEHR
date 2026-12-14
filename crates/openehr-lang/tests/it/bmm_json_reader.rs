// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The JSON serialisation of a `P_BMM` schema reads to the same `P_BMM_SCHEMA`
//! value as its ODIN serialisation.
//!
//! `docs/specs/openehr/LANG/docs/bmm_persistence/master04-syntax.adoc`
//! §Serialisation Formats: "Whatever the format, the same serialisation rules
//! apply". The vendored component schemas publish both serialisations of one
//! release, so every pair is read both ways and compared; a hand-written pair
//! pins the stamping of `P_BMM_CLASS.uid` and `source_schema_id`, the interval
//! and positional-list mappings, and the JSON-only refusals.

#![expect(
    clippy::panic,
    clippy::panic_in_result_fn,
    reason = "test diagnostics: a fixture that does not read, or an assertion, is how these tests fail"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use openehr_lang::v1_1::bmm_persistence::error::PBmmReadError;
use openehr_lang::v1_1::bmm_persistence::json_reader::read_schema_json;
use openehr_lang::v1_1::bmm_persistence::p_bmm_class::PBmmClass;
use openehr_lang::v1_1::bmm_persistence::p_bmm_schema::PBmmSchema;
use openehr_lang::v1_1::bmm_persistence::reader::read_schema;

/// The vendored component tree `openehr-codegen` reads.
fn components() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/openehr-codegen/vendor/bmm/components")
}

/// Every vendored component json BMM, relative to [`components`].
const JSON_SCHEMAS: &[&str] = &[
    "AM/json/openehr_am_1.4.0.bmm.json",
    "AM/json/openehr_am_2.2.0.bmm.json",
    "AM/json/openehr_am_2.3.0.bmm.json",
    "AM/json/openehr_am_2.4.0.bmm.json",
    "BASE/json/openehr_base_1.0.4.bmm.json",
    "BASE/json/openehr_base_1.1.0.bmm.json",
    "BASE/json/openehr_base_1.2.0.bmm.json",
    "BASE/json/openehr_base_1.3.0.bmm.json",
    "LANG/json/openehr_lang_1.0.0.bmm.json",
    "LANG/json/openehr_lang_1.1.0-bmm3.bmm.json",
    "LANG/json/openehr_lang_1.1.0.bmm.json",
    "RM/json/openehr_rm_1.0.2.bmm.json",
    "RM/json/openehr_rm_1.0.3.bmm.json",
    "RM/json/openehr_rm_1.0.4.bmm.json",
    "RM/json/openehr_rm_1.1.0.bmm.json",
    "RM/json/openehr_rm_1.2.0.bmm.json",
    "TERM/json/openehr_term_3.0.0.bmm.json",
    "TERM/json/openehr_term_3.1.0.bmm.json",
];

/// The vendored json schemas the strict reader refuses, each with the element
/// its message names.
///
/// AM 2.4.0's json gives the `P_BMM_GENERIC_PROPERTY` `value_sets` a
/// `cardinality`, which only `P_BMM_CONTAINER_PROPERTY` declares
/// (`LANG/docs/UML/classes/org.openehr.lang.bmm_persistence.p_bmm_generic_property.adoc`
/// §Attributes); its ODIN twin carries none.
const REFUSED_JSON: &[(&str, &str)] = &[(
    "AM/json/openehr_am_2.4.0.bmm.json",
    "ARCHETYPE_TERMINOLOGY/properties/value_sets: attribute `cardinality`",
)];

/// The adjudicated refusal of `file`, when [`REFUSED_JSON`] names it.
fn refused(file: &str) -> Option<&'static str> {
    REFUSED_JSON
        .iter()
        .find(|(refused, _)| *refused == file)
        .map(|(_, detail)| *detail)
}

/// `debug` with the white space after every escaped newline removed.
///
/// LANG `odin/master07-leaf_data.adoc` §Strings computes a multi-line ODIN
/// string "with the removal of white space leaders up to the left-most character
/// of the first line"; json has no such rule, so the published json keeps the
/// leaders and the two readings are compared without them.
fn without_leaders(debug: &str) -> String {
    let mut out = String::with_capacity(debug.len());
    let mut rest = debug;
    while let Some(at) = rest.find("\\n") {
        let (head, tail) = rest.split_at(at + 2);
        out.push_str(head);
        rest = tail.trim_start_matches(' ');
    }
    out.push_str(rest);
    out
}

/// The attributes the published json writes at their default where its ODIN
/// twin leaves them out, each with the value that means "absent".
///
/// `documentation` is written `""` for an element with none
/// (`LANG/docs/UML/classes/org.openehr.lang.bmm_persistence.p_bmm_model_element.adoc`
/// §Attributes types it `0..1`), and a function parameter's `is_nullable` is
/// written `false`, its declared `{default = false}`
/// (`…org.openehr.lang.bmm3.bmm_formal_element.adoc` §Attributes).
const DEFAULT_AS_ABSENT: &[(&str, &str)] = &[("documentation", "\"\","), ("is_nullable", "false,")];

/// `debug` with every attribute of [`DEFAULT_AS_ABSENT`] read as absent where
/// it holds its default.
fn defaults_as_absent(debug: &str) -> String {
    let lines: Vec<&str> = debug.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        let absent = DEFAULT_AS_ABSENT.iter().find(|(name, value)| {
            line.trim() == format!("{name}: Some(")
                && lines.get(i + 1).map(|l| l.trim()) == Some(*value)
                && lines.get(i + 2).map(|l| l.trim()) == Some("),")
        });
        if let Some((name, _)) = absent {
            let indent = line.len() - line.trim_start().len();
            out.push(format!("{}{name}: None,", " ".repeat(indent)));
            i += 3;
        } else {
            out.push((*line).to_owned());
            i += 1;
        }
    }
    out.join("\n")
}

/// The pretty-printed reading of `class`, in the form both serialisations share.
fn shared_form(class: &PBmmClass) -> String {
    defaults_as_absent(&without_leaders(&format!("{class:#?}")))
}

/// Reads `file` under [`components`] as text.
fn source(file: &str) -> String {
    let path = components().join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Compares two readings class by class before the whole value, so a
/// difference names the class it is in.
fn assert_same_reading(label: &str, json: &PBmmSchema, odin: &PBmmSchema) {
    for (list, json_list, odin_list) in [
        (
            "primitive_types",
            &json.primitive_types,
            &odin.primitive_types,
        ),
        (
            "class_definitions",
            &json.class_definitions,
            &odin.class_definitions,
        ),
    ] {
        let json_list = json_list
            .iter()
            .flat_map(BTreeMap::values)
            .collect::<Vec<_>>();
        let odin_list = odin_list
            .iter()
            .flat_map(BTreeMap::values)
            .collect::<Vec<_>>();
        assert_eq!(
            json_list
                .iter()
                .map(|class| class.name())
                .collect::<Vec<_>>(),
            odin_list
                .iter()
                .map(|class| class.name())
                .collect::<Vec<_>>(),
            "{label}: the {list} differ in membership or order"
        );
        for (json_class, odin_class) in json_list.iter().zip(odin_list) {
            let json_text = shared_form(json_class);
            let odin_text = shared_form(odin_class);
            assert!(
                json_text == odin_text,
                "{label}: {list}/{} reads differently: {}",
                json_class.name(),
                first_difference(&json_text, &odin_text)
            );
        }
    }
    assert_eq!(
        json.packages, odin.packages,
        "{label}: the package trees differ"
    );
    let headers = |schema: &PBmmSchema| PBmmSchema {
        primitive_types: None,
        class_definitions: None,
        ..schema.clone()
    };
    assert_eq!(
        headers(json),
        headers(odin),
        "{label}: the schema headers differ"
    );
}

/// The first line where two pretty-printed readings part, with the field path
/// leading to it, so a parity failure names the field that differs.
fn first_difference(json: &str, odin: &str) -> String {
    let mut open: Vec<&str> = Vec::new();
    for (json_line, odin_line) in json.lines().zip(odin.lines()) {
        if json_line != odin_line {
            return format!(
                "under {}:\n  json: {json_line}\n  odin: {odin_line}",
                open.join(" > ")
            );
        }
        let trimmed = json_line.trim();
        if trimmed.ends_with('{') || trimmed.ends_with('[') || trimmed.ends_with('(') {
            open.push(trimmed);
        } else if trimmed.starts_with('}') || trimmed.starts_with(']') || trimmed.starts_with(')') {
            open.pop();
        }
    }
    format!(
        "one reading is a prefix of the other ({} vs {} lines)",
        json.lines().count(),
        odin.lines().count()
    )
}

#[test]
fn every_component_schema_published_in_both_serialisations_reads_to_one_value() {
    let mut pairs = 0usize;
    for file in JSON_SCHEMAS {
        let odin_file = file
            .replace("/json/", "/odin/")
            .replace(".bmm.json", ".bmm");
        if !components().join(&odin_file).exists() || refused(file).is_some() {
            continue;
        }
        let json = read_schema_json(&source(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let odin = read_schema(&source(&odin_file)).unwrap_or_else(|e| panic!("{odin_file}: {e}"));
        assert_same_reading(file, &json, &odin);
        pairs += 1;
    }
    // Eighteen json schemas; the ODIN twins of BASE 1.3.0, RM 1.2.0, AM 1.4.0,
    // TERM 3.1.0 and LANG 1.1.0 are not vendored, since only their json carries
    // the release, and AM 2.4.0's json does not read (`REFUSED_JSON`).
    assert_eq!(pairs, 12);
}

#[test]
fn every_component_json_schema_reads() {
    for file in JSON_SCHEMAS {
        let read = read_schema_json(&source(file));
        if let Some(detail) = refused(file) {
            let Err(error @ PBmmReadError::UnknownAttribute { .. }) = read else {
                panic!("{file}: expected the adjudicated refusal, got {read:?}");
            };
            let message = error.to_string();
            assert!(message.contains(detail), "{file}: {message}");
            continue;
        }
        let schema = read.unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(
            schema.class_definitions.is_some(),
            "{file}: no class definitions were read"
        );
    }
}

/// A small schema in ODIN, exercising both class lists, an interface, a
/// cardinality range and a positional generic-parameter list.
const ODIN_SCHEMA: &str = r#"
bmm_version = <"2.4">
rm_publisher = <"test">
schema_name = <"json_reader">
rm_release = <"1.0.0">
packages = <
    ["org.test"] = <
        name = <"org.test">
        classes = <"Any", "Integer", "WHOLE", "ACCESS">
    >
>
primitive_types = <
    ["Any"] = <
        name = <"Any">
        is_abstract = <True>
    >
    ["Integer"] = <
        name = <"Integer">
        ancestors = <"Any">
    >
>
class_definitions = <
    ["ACCESS"] = (P_BMM_INTERFACE) <
        name = <"ACCESS">
        functions = <
            ["count"] = <
                name = <"count">
                result = (P_BMM_SIMPLE_TYPE) <
                    type = <"Integer">
                >
            >
        >
    >
    ["WHOLE"] = <
        name = <"WHOLE">
        ancestors = <"Any">
        invariants = <
            ["Parts_valid"] = <"not parts.is_empty">
        >
        properties = <
            ["parts"] = (P_BMM_CONTAINER_PROPERTY) <
                name = <"parts">
                type_def = <
                    container_type = <"List">
                    type = <"Integer">
                >
                cardinality = <|>=1|>
            >
            ["table"] = (P_BMM_GENERIC_PROPERTY) <
                name = <"table">
                type_def = <
                    root_type = <"Hash">
                    generic_parameters = <
                        [1] = <"Integer">
                        [2] = (P_BMM_GENERIC_TYPE) <
                            root_type = <"List">
                            generic_parameters = <"Integer">
                        >
                    >
                >
            >
            ["size"] = (P_BMM_SINGLE_PROPERTY) <
                name = <"size">
                type = <"Integer">
                is_mandatory = <True>
            >
        >
    >
>
"#;

/// [`ODIN_SCHEMA`] in JSON, as `bmm-publisher` writes it.
const JSON_SCHEMA: &str = r#"{
    "bmm_version": "2.4",
    "rm_publisher": "test",
    "schema_name": "json_reader",
    "rm_release": "1.0.0",
    "packages": {
        "org.test": {"name": "org.test", "classes": ["Any", "Integer", "WHOLE", "ACCESS"]}
    },
    "primitive_types": {
        "Any": {"name": "Any", "is_abstract": true},
        "Integer": {"name": "Integer", "ancestors": ["Any"]}
    },
    "class_definitions": {
        "ACCESS": {
            "_type": "P_BMM_INTERFACE",
            "name": "ACCESS",
            "functions": {
                "count": {"name": "count", "result": {"_type": "P_BMM_SIMPLE_TYPE", "type": "Integer"}}
            }
        },
        "WHOLE": {
            "name": "WHOLE",
            "ancestors": ["Any"],
            "invariants": {"Parts_valid": "not parts.is_empty"},
            "properties": {
                "parts": {
                    "_type": "P_BMM_CONTAINER_PROPERTY",
                    "name": "parts",
                    "type_def": {"container_type": "List", "type": "Integer"},
                    "cardinality": {"lower": 1, "upper_unbounded": true}
                },
                "table": {
                    "_type": "P_BMM_GENERIC_PROPERTY",
                    "name": "table",
                    "type_def": {
                        "root_type": "Hash",
                        "generic_parameters": [
                            "Integer",
                            {"_type": "P_BMM_GENERIC_TYPE", "root_type": "List", "generic_parameters": ["Integer"]}
                        ]
                    }
                },
                "size": {"_type": "P_BMM_SINGLE_PROPERTY", "name": "size", "type": "Integer", "is_mandatory": true}
            }
        }
    }
}"#;

/// The class named `name` in either class list of `schema`.
fn class<'a>(schema: &'a PBmmSchema, name: &str) -> &'a PBmmClass {
    schema
        .primitive_types
        .iter()
        .flat_map(BTreeMap::values)
        .chain(schema.class_definitions.iter().flat_map(BTreeMap::values))
        .find(|class| class.name() == name)
        .unwrap_or_else(|| panic!("{name} was not read"))
}

#[test]
fn the_json_form_reads_to_the_odin_value() -> Result<(), PBmmReadError> {
    let json = read_schema_json(JSON_SCHEMA)?;
    let odin = read_schema(ODIN_SCHEMA)?;
    assert_same_reading("json_reader", &json, &odin);
    Ok(())
}

#[test]
fn a_missing_upper_unbounded_reads_from_the_presence_of_upper() -> Result<(), PBmmReadError> {
    // master04-syntax.adoc §Serialisation Formats (Intervals): "A reader treats a
    // missing `_upper_unbounded_` as `true` when `_upper_` is also missing, and as
    // `false` when `_upper_` is present."
    let open = edited(
        r#"{"lower": 1, "upper_unbounded": true}"#,
        r#"{"lower": 1}"#,
    );
    assert_same_reading(
        "upper missing",
        &read_schema_json(&open)?,
        &read_schema(ODIN_SCHEMA)?,
    );

    let bounded = edited(
        r#"{"lower": 1, "upper_unbounded": true}"#,
        r#"{"lower": 1, "upper": 4}"#,
    );
    let odin = ODIN_SCHEMA.replacen("<|>=1|>", "<|1..4|>", 1);
    assert_ne!(
        odin, ODIN_SCHEMA,
        "the ODIN fixture no longer carries |>=1|"
    );
    assert_same_reading(
        "upper present",
        &read_schema_json(&bounded)?,
        &read_schema(&odin)?,
    );
    Ok(())
}

#[test]
fn the_json_reader_stamps_uid_and_source_schema_id_in_document_order() -> Result<(), PBmmReadError>
{
    let schema = read_schema_json(JSON_SCHEMA)?;
    let id = schema.schema_id();
    // Numbering runs over every entry in document order; the interface keeps its
    // position (3) but carries no uid.
    for (name, uid) in [("Any", 1), ("Integer", 2), ("WHOLE", 4)] {
        let class = class(&schema, name);
        assert_eq!(class.uid(), Some(uid), "{name}: uid");
        assert_eq!(
            class.source_schema_id(),
            Some(id.as_str()),
            "{name}: source_schema_id"
        );
    }
    // A P_BMM_INTERFACE declares neither attribute (p_bmm_interface.adoc §Attributes).
    let access = class(&schema, "ACCESS");
    assert_eq!(access.uid(), None);
    assert_eq!(access.source_schema_id(), None);
    Ok(())
}

/// [`JSON_SCHEMA`] with `from` replaced by `to`, asserting the edit applies.
fn edited(from: &str, to: &str) -> String {
    assert!(
        JSON_SCHEMA.contains(from),
        "the fixture no longer contains {from:?}"
    );
    JSON_SCHEMA.replacen(from, to, 1)
}

#[test]
fn a_repeated_member_name_is_refused() {
    let text = edited(
        r#""rm_release": "1.0.0","#,
        r#""rm_release": "1.0.0", "rm_release": "1.0.1","#,
    );
    assert!(matches!(
        read_schema_json(&text),
        Err(PBmmReadError::Json { .. })
    ));
}

#[test]
fn malformed_json_is_refused() {
    assert!(matches!(
        read_schema_json("{\"bmm_version\": "),
        Err(PBmmReadError::Json { .. })
    ));
}

#[test]
fn a_null_member_is_refused() {
    let text = edited(
        r#""type": "Integer", "is_mandatory": true"#,
        r#""type": null"#,
    );
    assert!(matches!(
        read_schema_json(&text),
        Err(PBmmReadError::WrongValueShape { found: "null", .. })
    ));
}

#[test]
fn an_inconsistent_cardinality_is_refused() {
    // Lower_included_valid: an unbounded side is never included
    // (BASE org.openehr.base.foundation_types.interval.adoc §Invariants).
    for limits in [
        r#"{"lower": 1, "lower_unbounded": true}"#,
        r#"{"upper_unbounded": true, "upper_included": true}"#,
        r#"{"lower": "1"}"#,
    ] {
        let text = edited(r#"{"lower": 1, "upper_unbounded": true}"#, limits);
        assert!(
            matches!(
                read_schema_json(&text),
                Err(PBmmReadError::UnsupportedCardinality { .. })
            ),
            "{limits} must be refused"
        );
    }
    let text = edited(
        r#""upper_unbounded": true}"#,
        r#""upper_unbounded": true, "width": 2}"#,
    );
    assert!(matches!(
        read_schema_json(&text),
        Err(PBmmReadError::UnknownAttribute { .. })
    ));
}

#[test]
fn a_member_the_p_bmm_model_does_not_declare_is_refused() {
    let text = edited(
        r#""name": "WHOLE","#,
        r#""name": "WHOLE", "colour": "blue","#,
    );
    assert!(matches!(
        read_schema_json(&text),
        Err(PBmmReadError::UnknownAttribute { .. })
    ));
}
