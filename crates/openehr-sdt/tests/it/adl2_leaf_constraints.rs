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
    build_web_template_v2_4(&opt, &[]).unwrap_or_else(|e| panic!("build {leaf}: {e}"))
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
        let rm_type = value
            .pointer("/_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        *first(&mut record, rm_type).unwrap_or_else(|| panic!("{leaf}: no such value")) =
            value.clone();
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
fn units_meet_one_of_the_texts_and_regexes() {
    holds(
        "DV_QUANTITY[id6] matches { units matches {/mm.*/} }",
        &[quantity("mm[Hg]", 1)],
        &[quantity("kPa", 1)],
    );
    holds(
        "DV_QUANTITY[id6] matches { units matches {\"kPa\", /mm.*/} }",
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

/// `P12M` is 365.04 days and `P1Y` 365.24 (BASE `time_definitions.adoc`).
#[test]
fn a_duration_outside_its_range_is_refused() {
    let duration = |text: &str| value("DV_DURATION", text);
    holds(
        "DV_DURATION[id6] matches { value matches {|P0D..P10Y|} }",
        &[duration("P1Y"), duration("P0D")],
        &[duration("-P1Y"), duration("P11Y")],
    );
    holds(
        "DV_DURATION[id6] matches { value matches {|>=P1Y|} }",
        &[duration("P1Y")],
        &[duration("P12M")],
    );
}

#[test]
fn a_field_that_the_pattern_of_a_duration_leaves_out_is_refused() {
    holds(
        "DV_DURATION[id6] matches { value matches {PYM} }",
        &[value("DV_DURATION", "P1Y2M")],
        &[value("DV_DURATION", "P3D")],
    );
}
