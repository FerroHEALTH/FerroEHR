// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! PROC Release-1.7.0 Task Planning archetypes against
//! [`TASK_PLANNING_RM`], the RM 1.2.0 extended by the generated PROC 1.7.0
//! and LANG 1.0.0 class tables as the `ExtendedRmModel` docs construct it (`AOM2/master11-rm_adaptation.adoc`; `master04.5` §Validity
//! Rules VCORM, VCARM).

use std::path::Path;

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::{Severity, ValidationCode};
use openehr_adl::validate::rm::{
    ProductionRmModel, RmModel, production_model_governs, validate_rm_conformance,
};
use openehr_adl::validate::rm_extended::ExtendedRmModel;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_rm::v1_2::model::{ClassTable, RmClass};

/// The RM 1.2.0 extended by the PROC 1.7.0 table and the LANG 1.0.0 table it
/// includes.
static TASK_PLANNING_RM: ExtendedRmModel =
    ExtendedRmModel::new("openEHR RM 1.2.0 with PROC 1.7.0 Task Planning", &TABLES);

static TABLES: [&ClassTable; 2] = [
    &openehr_proc::v1_7::model::TABLE,
    &openehr_proc::v1_7::model::LANG_TABLE,
];

const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/corpus/adl2-reference/validity/templates"
);

/// A Task Planning archetype over the PROC 1.7.0 classes the ADL2 examples
/// use; `{decision}` is the `DECISION_GROUP` attribute carrying its test.
const PLAN: &str = "archetype (adl_version=2.0.6; rm_release=1.0.0)
\topenEHR-TASK_PLANNING-TASK_PLAN.rm_check.v0.0.1

language
\toriginal_language = <[ISO_639-1::en]>

description
\toriginal_author = <
\t\t[\"name\"] = <\"FerroEHR\">
\t>
\tdetails = <
\t\t[\"en\"] = <
\t\t\tlanguage = <[ISO_639-1::en]>
\t\t\tpurpose = <\"RM conformance of the Task Planning classes.\">
\t\t>
\t>
\tlifecycle_state = <\"unmanaged\">

definition
\tTASK_PLAN[id1] matches {
\t\tdefinition matches {
\t\t\tTASK_GROUP[id2] matches {
\t\t\t\texecution_type matches {\"sequential\"}
\t\t\t\tmembers matches {
\t\t\t\t\tPERFORMABLE_TASK<DEFINED_ACTION>[id3] matches {
\t\t\t\t\t\taction matches {
\t\t\t\t\t\t\tDEFINED_ACTION[id4]
\t\t\t\t\t\t}
\t\t\t\t\t}
\t\t\t\t\tDECISION_GROUP[id5] matches {
\t\t\t\t\t\t{decision} matches {
\t\t\t\t\t\t\tCONTEXT_EXPRESSION<TYPE_DEF_BOOLEAN>[id6] matches {
\t\t\t\t\t\t\t\texpression matches {\"/data/score > 3\"}
\t\t\t\t\t\t\t}
\t\t\t\t\t\t}
\t\t\t\t\t\tmembers matches {
\t\t\t\t\t\t\tDECISION_BRANCH[id7]
\t\t\t\t\t\t}
\t\t\t\t\t}
\t\t\t\t}
\t\t\t}
\t\t}
\t}

terminology
\tterm_definitions = <
\t\t[\"en\"] = <
\t\t\t[\"id1\"] = <text = <\"plan\"> description = <\"plan\">>
\t\t\t[\"id2\"] = <text = <\"group\"> description = <\"group\">>
\t\t\t[\"id3\"] = <text = <\"task\"> description = <\"task\">>
\t\t\t[\"id4\"] = <text = <\"action\"> description = <\"action\">>
\t\t\t[\"id5\"] = <text = <\"decision\"> description = <\"decision\">>
\t\t\t[\"id6\"] = <text = <\"test\"> description = <\"test\">>
\t\t\t[\"id7\"] = <text = <\"branch\"> description = <\"branch\">>
\t\t>
\t>
";

/// The error codes of `archetype` validated against `rm`.
fn rm_errors(archetype: &Archetype, rm: &dyn RmModel) -> Vec<ValidationCode> {
    validate_rm_conformance(archetype, rm, Dialect::Adl2)
        .into_iter()
        .filter(|issue| issue.severity == Severity::Error)
        .map(|issue| issue.code)
        .collect()
}

#[test]
fn task_planning_classes_conform_to_the_extended_model() {
    let plan = PLAN.replace("{decision}", "value");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert!(errors.is_empty(), "clean under PROC 1.7.0: {errors:?}");
    for rm_type in [
        "TASK_PLAN",
        "TASK_GROUP",
        "DECISION_GROUP",
        "PERFORMABLE_TASK<DEFINED_ACTION>",
        "CONTEXT_EXPRESSION<TYPE_DEF_BOOLEAN>",
    ] {
        assert!(TASK_PLANNING_RM.type_exists(rm_type), "{rm_type}");
        assert!(!ProductionRmModel.type_exists(rm_type), "{rm_type}");
    }
    assert_eq!(
        TASK_PLANNING_RM.conforms("CONTEXT_EXPRESSION", "CONTEXT_VALUE"),
        Some(true)
    );
    assert_eq!(
        TASK_PLANNING_RM.conforms("TASK_PLAN", "CONTENT_ITEM"),
        Some(true)
    );
    let expression = openehr_proc::v1_7::model::TABLE
        .classes
        .iter()
        .find(|class| class.name == "CONTEXT_EXPRESSION")
        .expect("CONTEXT_EXPRESSION in the PROC table");
    let [binding] = expression.generic_ancestors else {
        panic!("one generic ancestor: {:?}", expression.generic_ancestors);
    };
    assert_eq!(binding.name, "CONTEXT_VALUE");
    let [argument] = binding.params else {
        panic!("one argument: {:?}", binding.params);
    };
    assert_eq!(
        (argument.name, argument.formal),
        ("EL_TYPE_DEF", Some("TT"))
    );
}

#[test]
fn the_production_model_refuses_the_root_type() {
    let plan = PLAN.replace("{decision}", "value");
    assert!(
        rm_errors(
            &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
            &ProductionRmModel
        )
        .contains(&ValidationCode::Vcorm)
    );
}

#[test]
fn an_attribute_the_tables_lack_raises_vcarm() {
    // NOTE: PROC 1.7.0 docs/UML/classes/decision_group.adoc names the attribute `value`.
    let plan = PLAN.replace("{decision}", "test");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert_eq!(errors, [ValidationCode::Vcarm]);
}

#[test]
fn an_unknown_class_still_raises_vcorm() {
    let plan = PLAN
        .replace("{decision}", "value")
        .replace("DECISION_BRANCH[id7]", "DECISION_LEAF[id7]");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert_eq!(errors, [ValidationCode::Vcorm]);
}

#[test]
fn the_vendored_task_planning_artefacts_conform() {
    let mut checked = 0;
    for entry in std::fs::read_dir(TEMPLATES).expect("the templates directory") {
        let path = entry.expect("a directory entry").path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with("openehr-TASK_PLANNING-") {
            continue;
        }
        let src = std::fs::read_to_string(Path::new(&path)).expect("a readable artefact");
        let archetype = parse_artefact(&src, Dialect::Adl2).expect("the artefact parses");
        assert!(!production_model_governs(&archetype), "{name}");
        // TODO(#7424): judge the enumeration constraints once the PROC enumerations'
        // underlying type is decided.
        let errors: Vec<ValidationCode> = rm_errors(&archetype, &TASK_PLANNING_RM)
            .into_iter()
            .filter(|code| *code != ValidationCode::Vcormen)
            .collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
        checked += 1;
    }
    assert_eq!(checked, 6, "the six TASK_PLANNING validity artefacts");
}

#[test]
fn every_type_the_proc_table_names_resolves() {
    let missing = unresolved(openehr_proc::v1_7::model::TABLE.classes);
    assert!(missing.is_empty(), "unresolved: {missing:?}");
}

#[test]
fn the_lang_table_resolves_but_for_the_types_lang_1_0_0_leaves_undefined() {
    let missing = unresolved(openehr_proc::v1_7::model::LANG_TABLE.classes);
    // NOTE: openehr_lang_1.0.0.bmm.json types routine results `void` and `""`,
    // and `EL_CASE.value_constraint` as AM's `C_OBJECT`.
    assert_eq!(
        missing
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        ["", "C_OBJECT", "void"].into_iter().collect()
    );
    for lang_type in ["EL_TYPE_DEF", "TYPE_DEF_BOOLEAN", "TYPE_DEF_DATE_TIME"] {
        assert!(TASK_PLANNING_RM.type_exists(lang_type), "{lang_type}");
    }
}

/// The types `classes` name that [`TASK_PLANNING_RM`] does not define.
fn unresolved(classes: &[RmClass]) -> Vec<&'static str> {
    classes
        .iter()
        .flat_map(named_types)
        .filter(|name| !TASK_PLANNING_RM.type_exists(name))
        .collect()
}

/// Every type `class` names: its ancestors and each attribute's declared
/// type and generic arguments.
fn named_types(class: &RmClass) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = class.ancestors.to_vec();
    for attr in class.attributes.iter().chain(class.computed_attributes) {
        out.push(attr.declared_type);
        out.extend(attr.type_params.iter().map(|p| p.name));
    }
    out.extend(class.generic_ancestors.iter().map(|a| a.name));
    out
}
