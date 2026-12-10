// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! The CDS 3.0.0 draft's generated types (`draft::cds_3_0`, the `draft`
//! feature): the draft's worked example, the CHA2DS2-VASc decision module,
//! reads through the strict canonical-JSON codec and writes back to the same
//! document, and the reader refuses a member the BMM does not declare.

use openehr_cds::draft::cds_3_0::module::decision_module::DecisionModule;
use openehr_cds::draft::cds_3_0::module::module_id::ModuleId;
use serde_json::{Value, json};

/// The worked example the CDS 3.0.0 draft publishes beside its schema,
/// vendored with it by `scripts/vendor/ferrotask-drafts.sh`.
const EXAMPLE: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/cds/examples/cha2ds2_vasc.module.json"
);

#[test]
fn the_worked_example_reads_and_writes_back_unchanged() {
    let value: Value = serde_json::from_str(EXAMPLE).expect("the vendored example is JSON");
    let module: DecisionModule =
        serde_json::from_value(value.clone()).expect("the example module reads");
    assert_eq!(
        serde_json::to_value(&module).expect("the module writes"),
        value,
        "the module writes back to the example"
    );
}

#[test]
fn a_module_id_reads_and_writes_back() {
    let value = json!({ "_type": "MODULE_ID", "value": "org.example::cha2ds2_vasc.v1.0.0-rc.1" });
    let id: ModuleId = serde_json::from_value(value.clone()).expect("the id reads");
    assert_eq!(
        serde_json::to_value(&id).expect("the id writes"),
        value,
        "the id writes back"
    );
}

#[test]
fn the_reader_refuses_an_undeclared_member() {
    let mut value: Value = serde_json::from_str(EXAMPLE).expect("the vendored example is JSON");
    value["guideline_stepp"] = json!("1");
    assert!(
        serde_json::from_value::<DecisionModule>(value).is_err(),
        "an undeclared member is refused"
    );
    let mut misspelt: Value = serde_json::from_str(EXAMPLE).expect("the vendored example is JSON");
    let kind = misspelt["kind"].take();
    misspelt["knd"] = kind;
    assert!(
        serde_json::from_value::<DecisionModule>(misspelt).is_err(),
        "a misspelt member is refused"
    );
}

/// The draft BMM the class table is generated from.
const BMM: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/cds/openehr_cds_3.0.0-draft.bmm.json"
);

/// A BMM type (`type`, or a `type_def` with `root_type` or `container_type`)
/// written `Root<Arg, …>`.
fn bmm_type(node: &Value) -> String {
    let def = node.get("type_def").unwrap_or(node);
    let simple = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => bmm_type(other),
    };
    if let Some(root) = def.get("root_type").and_then(Value::as_str) {
        let args: Vec<String> = def["generic_parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .map(simple)
            .collect();
        format!("{root}<{}>", args.join(", "))
    } else if let Some(container) = def.get("container_type").and_then(Value::as_str) {
        format!("{container}<{}>", simple(&def["type"]))
    } else {
        simple(&def["type"])
    }
}

/// A generated type reference written as [`bmm_type`] writes a BMM type.
fn table_type(t: &openehr_rm::v1_2::model::RmTypeRef) -> String {
    let name = t.formal.unwrap_or(t.name);
    if t.params.is_empty() {
        name.to_owned()
    } else {
        let args: Vec<String> = t.params.iter().map(table_type).collect();
        format!("{name}<{}>", args.join(", "))
    }
}

#[test]
fn decision_context_carries_every_bmm_function_with_its_signature() {
    let bmm: Value = serde_json::from_str(BMM).expect("the vendored BMM is JSON");
    let declared = bmm["class_definitions"]["DECISION_CONTEXT"]["functions"]
        .as_object()
        .expect("DECISION_CONTEXT declares functions");
    let want: Vec<String> = declared
        .iter()
        .map(|(name, f)| {
            let parameters: Vec<String> = f
                .get("parameters")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(p, node)| format!("{p}: {}", bmm_type(node)))
                .collect();
            format!(
                "{name}({}): {}",
                parameters.join(", "),
                bmm_type(&f["result"])
            )
        })
        .collect();
    let class = openehr_cds::draft::cds_3_0::model::TABLE
        .classes
        .iter()
        .find(|c| c.name == "DECISION_CONTEXT")
        .expect("the table carries DECISION_CONTEXT");
    let got: Vec<String> = class
        .functions
        .iter()
        .map(|f| {
            let parameters: Vec<String> = f
                .parameters
                .iter()
                .map(|p| format!("{}: {}", p.name, table_type(&p.param_type)))
                .collect();
            format!(
                "{}({}): {}",
                f.name,
                parameters.join(", "),
                table_type(&f.result)
            )
        })
        .collect();
    assert_eq!(got, want);
    assert!(got.len() > 50, "{} functions", got.len());
    let plus = class.function("plus").expect("plus is in the table");
    assert_eq!(plus.parameters.len(), 2);
    assert_eq!(plus.result.name, "Temporal");
    let meets = class.function("meets").expect("meets is in the table");
    assert_eq!(
        table_type(&meets.parameters[0].param_type),
        "Interval<Ordered>"
    );
    assert!(class.function("is_present").is_some());
}
