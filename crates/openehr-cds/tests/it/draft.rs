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
