// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The CDS 3.0.0 draft's generated types (`draft::cds_3_0`, the `draft`
//! feature): the draft's worked examples, the CHA2DS2-VASc and sepsis screen
//! decision modules, and a module in the draft's form read through the strict
//! canonical-JSON codec and write back to the same document, the reader
//! refuses a member the BMM does not declare, and the worked example material
//! (the sepsis screen module's signature, template pin and caller) holds
//! together.

use openehr_cds::draft::cds_3_0::module::decision_module::DecisionModule;
use openehr_cds::draft::cds_3_0::module::module_id::ModuleId;
use serde_json::{Value, json};

/// The worked CHA2DS2-VASc module the CDS 3.0.0 draft publishes beside its
/// schema, vendored with it by `scripts/vendor/ferrotask-drafts.sh`.
const CHA2DS2_VASC: &str = include_str!(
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

/// A digest in the draft's form.
fn digest(value: &str) -> Value {
    json!({ "_type": "CONTENT_DIGEST", "algorithm": "sha-256", "value": value })
}

/// A decision module that uses the members the restructured draft folded in:
/// the intended use on the module, a module pin as an `ARTEFACT_PIN`, the
/// test cases on the module and the approvals on its authentication.
fn module() -> Value {
    json!({
        "_type": "DECISION_MODULE",
        "original_language": { "_type": "Terminology_code",
            "terminology_id": "ISO_639-1", "code_string": "en" },
        "id": { "_type": "MODULE_ID", "value": "org.example::af_screen.v1.0.0" },
        "kind": "decision",
        "language_version": "3.0.0-draft",
        "rm_release": "1.2.0",
        "population": "Adults with atrial fibrillation",
        "intended_users": ["general practitioner"],
        "automation_ceiling": "proposal",
        "terminology": {
            "_type": "MODULE_TERMINOLOGY",
            "term_definitions": [{
                "_type": "TERM_SET",
                "language": "en",
                "terms": [{ "_type": "TERM", "code": "score", "text": "Score" }]
            }]
        },
        "dependencies": {
            "_type": "DEPENDENCY_MANIFEST",
            "rm_release": "1.2.0",
            "artefacts": [{
                "_type": "ARTEFACT_PIN",
                "kind": "module",
                "id": "org.example::cha2ds2_vasc.v1.0.0",
                "digest": digest("3f1c")
            }]
        },
        "test_cases": [
            { "_type": "TEST_CASE", "name": "no risk factor",
              "instant": { "_type": "Iso8601_date_time", "value": "2026-12-13T09:00:00Z" },
              "time_zone": "Europe/Amsterdam", "clinical_use": false },
            { "_type": "TEST_CASE", "name": "two risk factors",
              "instant": { "_type": "Iso8601_date_time", "value": "2026-12-13T09:00:00Z" },
              "time_zone": "Europe/Amsterdam", "clinical_use": true }
        ],
        "authentication": {
            "_type": "ARTEFACT_AUTHENTICATION",
            "digest": digest("9a7e"),
            "approvals": [{
                "_type": "ARTEFACT_APPROVAL",
                "approver": "org.example clinical safety officer",
                "approved": { "_type": "Iso8601_date_time", "value": "2026-12-12T16:00:00Z" },
                "digest": digest("9a7e")
            }]
        }
    })
}

#[test]
fn a_decision_module_reads_and_writes_back_unchanged() {
    let value = module();
    let module: DecisionModule =
        serde_json::from_value(value.clone()).expect("the decision module reads");
    assert_eq!(module.id.value, "org.example::af_screen.v1.0.0");
    assert_eq!(
        module.test_cases.as_deref().unwrap_or_default().len(),
        2,
        "the module carries its two test cases"
    );
    assert_eq!(
        serde_json::to_value(&module).expect("the module writes"),
        value,
        "the module writes back unchanged"
    );
}

/// The vendored module `text` read as a [`DecisionModule`], with the
/// document it was read from.
fn worked(text: &str) -> Result<(DecisionModule, Value), serde_json::Error> {
    let value: Value = serde_json::from_str(text)?;
    Ok((serde_json::from_value(value.clone())?, value))
}

#[test]
fn the_cha2ds2_vasc_module_reads_and_writes_back_unchanged() {
    let (module, value) = worked(CHA2DS2_VASC).expect("the worked module reads");
    assert_eq!(module.id.value, "org.example::cha2ds2_vasc.v1.0.0-rc.1");
    assert_eq!(
        module.test_cases.as_deref().unwrap_or_default().len(),
        3,
        "the module carries its three test cases"
    );
    assert_eq!(
        serde_json::to_value(&module).expect("the module writes"),
        value,
        "the module writes back to the example"
    );
}

#[test]
fn the_sepsis_screen_module_reads_and_writes_back_unchanged() {
    let (module, value) = worked(SEPSIS_SCREEN).expect("the worked module reads");
    assert_eq!(module.id.value, "org.example::sepsis_screen.v1.2.0");
    assert_eq!(
        module.test_cases.as_deref().unwrap_or_default().len(),
        5,
        "the module carries its five test cases"
    );
    assert_eq!(
        serde_json::to_value(&module).expect("the module writes"),
        value,
        "the module writes back to the example"
    );
}

#[test]
fn the_sepsis_screen_module_is_signed_under_the_vendored_public_key() {
    let (module, _) = worked(SEPSIS_SCREEN).expect("the worked module reads");
    let authentication = module
        .authentication
        .as_deref()
        .expect("a published module carries its authentication");
    let approvals = authentication
        .approvals
        .as_deref()
        .expect("a published module is approved");
    assert!(
        approvals
            .iter()
            .all(|approval| approval.digest.value == authentication.digest.value),
        "every approval is of the digest the module is authenticated by"
    );
    let signatures = authentication
        .signatures
        .as_deref()
        .expect("the module is signed");
    assert_eq!(signatures.len(), 1);
    let signature = &signatures[0];
    let key: Value = serde_json::from_str(SEPSIS_SCREEN_KEY).expect("the key is JSON");
    assert_eq!(key["kty"], "AKP");
    assert_eq!(key["alg"], "ML-DSA-65");
    assert_eq!(key["kid"], "example-content-2026-12");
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
    let (module, _) = worked(SEPSIS_SCREEN).expect("the worked module reads");
    let id = module.id.value;
    assert!(
        plan.to_string()
            .contains(&format!(r#"{{"_type":"MODULE_ID","value":"{id}"}}"#)),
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
    let mut value = module();
    value["guideline_stepp"] = json!("1");
    assert!(
        serde_json::from_value::<DecisionModule>(value).is_err(),
        "an undeclared member is refused"
    );
    let mut misspelt = module();
    let kind = misspelt["kind"].take();
    misspelt["knd"] = kind;
    assert!(
        serde_json::from_value::<DecisionModule>(misspelt).is_err(),
        "a misspelt member is refused"
    );
    let mut removed = module();
    removed["test_suites"] = json!([]);
    assert!(
        serde_json::from_value::<DecisionModule>(removed).is_err(),
        "a member the restructured draft removed is refused"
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
