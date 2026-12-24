// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A template's form fields carry the FLAT key of their first occurrence
//! (master04 §"Path Construction", §"Instance Indexing"), and leave the
//! composition context to `ctx/` (master04 §"Web Template Metadata", `inContext`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use openehr_its::opt14;
use openehr_sdt::flat::form::{FormField, form_fields};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;

fn vitals() -> Result<WebTemplate, Box<dyn std::error::Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates/vitals.opt");
    let xml = std::fs::read_to_string(path)?;
    Ok(build_web_template(&opt14::from_xml(&xml)?)?)
}

fn field<'a>(
    fields: &'a [FormField<'a>],
    prefix: &str,
    id: &str,
) -> Result<&'a FormField<'a>, String> {
    fields
        .iter()
        .find(|f| f.node.id == id && f.key.starts_with(prefix))
        .ok_or_else(|| format!("no field {id} under {prefix}"))
}

#[test]
fn a_repeating_node_takes_the_index_of_its_first_occurrence() {
    let wt = vitals().expect("the vitals template builds");
    let fields = form_fields(&wt);
    let temperature = field(
        &fields,
        "vitals/body_temperature:0/any_event:0/",
        "temperature",
    )
    .expect("the field is listed");
    assert_eq!(temperature.node.rm_type, "DV_QUANTITY");
    let expected = format!(
        "vitals/body_temperature:0/any_event:0/{}",
        temperature.node.flat_segment()
    );
    assert_eq!(temperature.key, expected);
}

#[test]
fn a_node_that_occurs_once_takes_no_index() {
    let wt = vitals().expect("the vitals template builds");
    let fields = form_fields(&wt);
    for f in &fields {
        let last = f.key.rsplit('/').next().unwrap_or_default();
        assert_eq!(
            last.contains(':'),
            f.node.is_repeating(),
            "{}: the last segment is indexed exactly when the node repeats",
            f.key
        );
    }
}

#[test]
fn the_context_fills_no_field() {
    let wt = vitals().expect("the vitals template builds");
    let fields = form_fields(&wt);
    assert!(!fields.is_empty(), "the vitals template has fields");
    assert!(
        fields.iter().all(|f| f.node.in_context != Some(true)),
        "an inContext node is written under ctx/, never as a field"
    );
    let keys: BTreeSet<&str> = fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys.len(), fields.len(), "each field has its own key");
}

#[test]
fn a_coded_leaf_is_one_field_with_its_inputs() {
    let wt = vitals().expect("the vitals template builds");
    let fields = form_fields(&wt);
    let symptom = field(&fields, "vitals/body_temperature:0/any_event:0/", "symptom")
        .expect("the field is listed");
    assert_eq!(symptom.node.rm_type, "DV_CODED_TEXT");
    assert!(
        symptom
            .node
            .inputs
            .iter()
            .any(|i| i.suffix.as_deref() == Some("code")),
        "the symptom field carries its |code input"
    );
}

/// A form asks for what only its sender can say: the statements the RM makes
/// mandatory (`instruction.adoc`, `ism_transition.adoc`, `interval_event.adoc`)
/// are fields, though the template constrains none of them, and none is
/// `inContext`, which a form leaves out.
#[test]
fn a_form_asks_for_the_statements_the_rm_makes_mandatory() {
    const CNF: &str = "docs/specs/openehr/CNF/tests/platform/robot/_resources/test_data_sets/valid_templates/minimal";
    let build = |path: &str| -> Result<WebTemplate, Box<dyn std::error::Error>> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path);
        let xml = std::fs::read_to_string(path)?;
        Ok(build_web_template(&opt14::from_xml(&xml)?)?)
    };
    for (template, asked) in [
        (
            format!("{CNF}/minimal_instruction.opt"),
            &["/narrative"][..],
        ),
        (
            format!("{CNF}/minimal_action.opt"),
            &["/ism_transition/current_state"][..],
        ),
        (
            "corpus/templates/cnf.tpl.sf_interval_event.opt".to_owned(),
            &["/width", "/math_function"][..],
        ),
    ] {
        let wt = build(&template).expect("the template builds");
        let fields = form_fields(&wt);
        for statement in asked {
            let field = fields
                .iter()
                .find(|f| f.key.ends_with(statement))
                .unwrap_or_else(|| panic!("{template} asks for {statement}"));
            assert_eq!(field.node.min, Some(1), "{}", field.key);
        }
    }
}
