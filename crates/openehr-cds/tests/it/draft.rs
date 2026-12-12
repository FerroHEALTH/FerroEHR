// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The CDS 3.0.0 draft's generated types (`draft::cds_3_0`, the `draft`
//! feature): the draft's worked examples, the CHA2DS2-VASc and sepsis screen
//! decision modules, read through the strict canonical-JSON codec and write
//! back to the same document, and the reader refuses a member the BMM does
//! not declare.

use openehr_cds::draft::cds_3_0::module::decision_module::DecisionModule;
use openehr_cds::draft::cds_3_0::module::module_id::ModuleId;
use serde_json::{Value, json};

/// The worked example the CDS 3.0.0 draft publishes beside its schema,
/// vendored with it by `scripts/vendor/ferrotask-drafts.sh`.
const EXAMPLE: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/cds/examples/cha2ds2_vasc.module.json"
);

/// The signed worked module the PROC 2.0.0 draft's worked plan calls.
const SEPSIS_SCREEN: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/cds/examples/sepsis_screen.module.json"
);

/// The public key of the sepsis screen module's example signature.
const SEPSIS_SCREEN_KEY: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/cds/examples/sepsis_screen.public.jwk.json"
);

/// The worked plan whose `DECISION_CALL` calls the sepsis screen module.
const SEPSIS_SCREENING_PLAN: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/proc/examples/sepsis_screening.work_plan.json"
);

/// The vendored drafts' provenance, with the sha256 each file was fetched
/// against.
const PROVENANCE: &str =
    include_str!("../../../../tools/openehr-codegen/vendor/drafts/PROVENANCE.md");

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
fn the_sepsis_screen_module_reads_and_writes_back_unchanged() {
    let value: Value = serde_json::from_str(SEPSIS_SCREEN).expect("the vendored module is JSON");
    let module: DecisionModule =
        serde_json::from_value(value.clone()).expect("the sepsis screen module reads");
    assert_eq!(module.id.value, "org.example::sepsis_screen.v1.2.0");
    let cases: usize = module
        .test_suites
        .iter()
        .flatten()
        .map(|suite| suite.cases.len())
        .sum();
    assert_eq!(cases, 5, "the module carries five test cases");
    assert_eq!(
        serde_json::to_value(&module).expect("the module writes"),
        value,
        "the module writes back to the example"
    );
}

#[test]
fn the_sepsis_screen_module_is_signed_under_the_vendored_public_key() {
    let module: DecisionModule =
        serde_json::from_str(SEPSIS_SCREEN).expect("the sepsis screen module reads");
    let authentication = module
        .authentication
        .as_deref()
        .expect("a published module carries its authentication");
    let signatures = authentication
        .signatures
        .as_deref()
        .expect("the module is signed");
    assert_eq!(signatures.len(), 1);
    let signature = &signatures[0];
    let key: Value = serde_json::from_str(SEPSIS_SCREEN_KEY).expect("the key is JSON");
    assert_eq!(key["kty"], "AKP");
    assert_eq!(key["alg"], "ML-DSA-65");
    assert_eq!(key["kid"], signature.key_id.as_str());
    assert_eq!(signature.signer, "org.example");
    assert!(
        key.get("priv").is_none(),
        "the vendored key is the public half only"
    );
}

#[test]
fn the_sepsis_screen_module_pins_the_vendored_template_by_digest() {
    let value: Value = serde_json::from_str(SEPSIS_SCREEN).expect("the vendored module is JSON");
    let pin = value["dependencies"]["artefacts"]
        .as_array()
        .expect("the manifest lists its artefacts")
        .iter()
        .find(|pin| pin["kind"] == "operational_template")
        .expect("the manifest pins the operational template");
    assert_eq!(pin["id"], "Sepsis screen");
    let digest = pin["digest"]["value"]
        .as_str()
        .expect("the template pin carries a digest");
    let row = PROVENANCE
        .lines()
        .find(|line| line.contains("`cds/examples/sepsis_screen.opt`"))
        .expect("the provenance lists the template");
    assert!(
        row.contains(&format!("`{digest}`")),
        "the module pins the template at the sha256 it was vendored against"
    );
}

#[test]
fn the_worked_plan_calls_the_sepsis_screen_module() {
    let plan: Value =
        serde_json::from_str(SEPSIS_SCREENING_PLAN).expect("the vendored plan is JSON");
    let module: DecisionModule =
        serde_json::from_str(SEPSIS_SCREEN).expect("the sepsis screen module reads");
    let text = plan.to_string();
    assert!(
        text.contains(&format!(
            r#"{{"_type":"MODULE_ID","value":"{}"}}"#,
            module.id.value
        )),
        "the plan's DECISION_CALL names the module"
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
