// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! PROC 2.0.0 draft Task Planning archetypes against [`TASK_PLANNING_RM`],
//! the RM 1.2.0 extended by the generated draft class table as the
//! `ExtendedRmModel` docs construct it (`AOM2/master11-rm_adaptation.adoc`;
//! `master04.5` §Validity Rules VCORM, VCARM).

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::{Severity, ValidationCode};
use openehr_adl::validate::rm::{ProductionRmModel, RmModel, validate_rm_conformance};
use openehr_adl::validate::rm_extended::ExtendedRmModel;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_rm::v1_2::model::{ClassTable, RmClass};

/// The RM 1.2.0 extended by the PROC 2.0.0 draft table and the CDS 3.0.0
/// draft table it includes.
static TASK_PLANNING_RM: ExtendedRmModel =
    ExtendedRmModel::new("openEHR RM 1.2.0 with the PROC 2.0.0 draft", &TABLES);

static TABLES: [&ClassTable; 2] = [
    &openehr_proc::draft::proc_2_0::model::TABLE,
    &openehr_cds::draft::cds_3_0::model::TABLE,
];

/// A task plan over the draft's group, task and choice classes;
/// `{condition}` is the `CHOICE_BRANCH` attribute carrying its test.
const PLAN: &str = "archetype (adl_version=2.4.0; rm_release=1.2.0)
\topenEHR-PROC-TASK_PLAN.rm_check.v1.0.0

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
\t\tbody matches {
\t\t\tTASK_GROUP[id2] matches {
\t\t\t\tmembers matches {
\t\t\t\t\tPERFORMABLE_TASK[id3]
\t\t\t\t\tCHOICE_GROUP[id4] matches {
\t\t\t\t\t\tbranches matches {
\t\t\t\t\t\t\tCHOICE_BRANCH[id5] matches {
\t\t\t\t\t\t\t\t{condition} matches {
\t\t\t\t\t\t\t\t\tBOOLEAN_CONTEXT_EXPRESSION[id6] matches {
\t\t\t\t\t\t\t\t\t\texpression matches {\"score > 3\"}
\t\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t}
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
\t\t\t[\"id4\"] = <text = <\"choice\"> description = <\"choice\">>
\t\t\t[\"id5\"] = <text = <\"branch\"> description = <\"branch\">>
\t\t\t[\"id6\"] = <text = <\"test\"> description = <\"test\">>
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
    let plan = PLAN.replace("{condition}", "condition");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert!(
        errors.is_empty(),
        "clean under the PROC 2.0.0 draft: {errors:?}"
    );
    for rm_type in [
        "TASK_PLAN",
        "TASK_GROUP",
        "CHOICE_GROUP",
        "PERFORMABLE_TASK",
        "BOOLEAN_CONTEXT_EXPRESSION",
    ] {
        assert!(TASK_PLANNING_RM.type_exists(rm_type), "{rm_type}");
        assert!(!ProductionRmModel.type_exists(rm_type), "{rm_type}");
    }
    assert_eq!(
        TASK_PLANNING_RM.conforms("BOOLEAN_CONTEXT_EXPRESSION", "CONTEXT_EXPRESSION"),
        Some(true)
    );
    assert_eq!(
        TASK_PLANNING_RM.conforms("TASK_PLAN", "LOCATABLE"),
        Some(true)
    );
}

#[test]
fn the_production_model_refuses_the_root_type() {
    let plan = PLAN.replace("{condition}", "condition");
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
    // NOTE: PROC 2.0.0 draft, CHOICE_BRANCH class: the attribute is `condition`.
    let plan = PLAN.replace("{condition}", "test");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert_eq!(errors, [ValidationCode::Vcarm]);
}

#[test]
fn an_unknown_class_still_raises_vcorm() {
    let plan = PLAN
        .replace("{condition}", "condition")
        .replace("PERFORMABLE_TASK[id3]", "PERFORMABLE_LEAF[id3]");
    let errors = rm_errors(
        &parse_artefact(&plan, Dialect::Adl2).expect("the plan parses"),
        &TASK_PLANNING_RM,
    );
    assert_eq!(errors, [ValidationCode::Vcorm]);
}

#[test]
fn every_type_the_proc_table_names_resolves() {
    let missing = unresolved(openehr_proc::draft::proc_2_0::model::TABLE.classes);
    assert!(missing.is_empty(), "unresolved: {missing:?}");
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
