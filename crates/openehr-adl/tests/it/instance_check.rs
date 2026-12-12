// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! PROC 2.0.0 draft `WORK_PLAN` instances checked against an OPT2 compiled from
//! a synthetic template over the RM extended by
//! `openehr_proc::draft::proc_2_0::model::TABLE`: one conforming instance, and
//! one violating instance per constraint kind (`AOM2/master04.2` §`Valid_value`).

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    reason = "integration-test assertions and fixture plumbing over canonical-JSON instances \
              outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::instance::{FindingKind, InstanceChecker, InstanceFinding};
use openehr_adl::opt::{RawOpt, create_opt};
use openehr_adl::parse::Dialect;
use openehr_adl::validate::rm_extended::ExtendedRmModel;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_rm::v1_2::model::ClassTable;
use serde_json::{Value, json};

/// The RM 1.2.0 extended by the PROC 2.0.0 draft classes.
static PROC_2_0_RM: ExtendedRmModel =
    ExtendedRmModel::new("openEHR RM 1.2.0 with the PROC 2.0.0 draft", &TABLES);

static TABLES: [&ClassTable; 1] = [&openehr_proc::draft::proc_2_0::model::TABLE];

/// The work plan archetype: a task plan whose group holds a hand-off to a
/// sepsis definition, performable tasks, and two slots; the lab order slot's
/// include binds through its open exclude (`ADL2/master04.3` §Formal Semantics
/// of include and exclude Constraints).
const WORK_PLAN: &str = r#"archetype (adl_version=2.4.0; rm_release=1.2.0)
    openEHR-PROC-WORK_PLAN.sepsis_pathway.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">
    original_author = <
        ["name"] = <"FerroEHR">
    >

definition
    WORK_PLAN[id1] matches {
        plans cardinality matches {1..2} matches {
            TASK_PLAN[id2] occurrences matches {1} matches {
                body matches {
                    TASK_GROUP[id3] matches {
                        members cardinality matches {1..4} matches {
                            HAND_OFF_TASK[id4] occurrences matches {0..1} matches {
                                target_definition existence matches {1} matches {
                                    DEFINITION_ID[id5] matches {
                                        value matches {/org\.example\.hospital::openEHR-PROC-WORK_PLAN\.sepsis_[a-z_]+\.v1\.[0-9]+\.[0-9]+/}
                                    }
                                }
                            }
                            PERFORMABLE_TASK[id6] occurrences matches {0..2} matches {
                                priority matches {
                                    DV_CODED_TEXT[id9] matches {
                                        defining_code matches {[ac1]}
                                    }
                                }
                                expected_duration matches {PThm}
                            }
                            allow_archetype DISPATCH_TASK[id7] occurrences matches {0..1} matches {
                                include
                                    archetype_id/value matches {/openEHR-PROC-DISPATCH_TASK\.lab_order(-[a-z_]+)*\.v1.*/}
                                exclude
                                    archetype_id/value matches {/.*/}
                            }
                            allow_archetype SUB_PLAN_TASK[id8] occurrences matches {0..1} matches {
                                include
                                    archetype_id/value matches {/openEHR-PROC-SUB_PLAN_TASK\..*\.v1.*/}
                            }
                        }
                        join_count matches {|1..3|}
                    }
                }
            }
        }
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <
                text = <"Sepsis pathway">
                description = <"Sepsis pathway work plan">
            >
            ["id2"] = <
                text = <"Ward plan">
                description = <"Ward task plan">
            >
            ["id4"] = <
                text = <"Hand off">
                description = <"Hand off to another pathway">
            >
            ["id6"] = <
                text = <"Task">
                description = <"A performable task">
            >
            ["id7"] = <
                text = <"Lab order">
                description = <"A lab order slot">
            >
            ["at1"] = <
                text = <"Urgent">
                description = <"Urgent priority">
            >
            ["at2"] = <
                text = <"Routine">
                description = <"Routine priority">
            >
            ["ac1"] = <
                text = <"Priorities">
                description = <"The task priorities">
            >
            ["id8"] = <
                text = <"Sub plan">
                description = <"A sub plan slot">
            >
        >
    >
    value_sets = <
        ["ac1"] = <
            id = <"ac1">
            members = <"at1", "at2">
        >
    >
"#;

/// The sub plan the template fills slot `id8` with.
const ESCALATION: &str = r#"archetype (adl_version=2.4.0; rm_release=1.2.0)
    openEHR-PROC-SUB_PLAN_TASK.escalation.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">
    original_author = <
        ["name"] = <"FerroEHR">
    >

definition
    SUB_PLAN_TASK[id1] matches {
        target_plan matches {/escalation_[a-z]+/}
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <
                text = <"Escalation">
                description = <"Escalation sub plan">
            >
        >
    >
"#;

/// The ward template: fills and closes slot `id8`, and removes the hand-off's
/// `description`.
const WARD: &str = r#"template (adl_version=2.4.0; rm_release=1.2.0)
    openEHR-PROC-WORK_PLAN.sepsis_pathway_ward.v1.0.0

specialize
    openEHR-PROC-WORK_PLAN.sepsis_pathway.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">
    original_author = <
        ["name"] = <"FerroEHR">
    >

definition
    WORK_PLAN[id1.1] matches {
        /plans[id2]/body[id3]/members matches {
            use_archetype SUB_PLAN_TASK[id8.1, openEHR-PROC-SUB_PLAN_TASK.escalation.v1]
            allow_archetype SUB_PLAN_TASK[id8] closed
        }
        /plans[id2]/body[id3]/members[id4]/description existence matches {0}
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1.1"] = <
                text = <"Ward sepsis pathway">
                description = <"Ward sepsis pathway work plan">
            >
        >
    >
"#;

fn parse(src: &str) -> Archetype {
    parse_artefact(src, Dialect::Adl2).unwrap_or_else(|e| panic!("parse failed: {e:?}"))
}

fn ward_opt() -> RawOpt {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse(WORK_PLAN));
    repo.insert(parse(ESCALATION));
    create_opt(&parse(WARD), &repo).unwrap_or_else(|e| panic!("create_opt failed: {e}"))
}

/// A conforming ward work plan.
fn conforming() -> Value {
    json!({
        "_type": "WORK_PLAN",
        "archetype_node_id": "openEHR-PROC-WORK_PLAN.sepsis_pathway_ward.v1.0.0",
        "plans": [{
            "_type": "TASK_PLAN",
            "archetype_node_id": "id2",
            "body": {
                "_type": "TASK_GROUP",
                "archetype_node_id": "id3",
                "members": [
                    {
                        "_type": "HAND_OFF_TASK",
                        "archetype_node_id": "id4",
                        "target_definition": {
                            "_type": "DEFINITION_ID",
                            "value": "org.example.hospital::openEHR-PROC-WORK_PLAN.sepsis_icu.v1.0.0"
                        }
                    },
                    {
                        "_type": "PERFORMABLE_TASK",
                        "archetype_node_id": "id6",
                        "priority": {
                            "_type": "DV_CODED_TEXT",
                            "value": "Urgent",
                            "defining_code": {
                                "terminology_id": { "value": "local" },
                                "code_string": "at1"
                            }
                        },
                        "expected_duration": "PT1H30M"
                    },
                    {
                        "_type": "SUB_PLAN_TASK",
                        "archetype_node_id": "openEHR-PROC-SUB_PLAN_TASK.escalation.v1.0.0",
                        "target_plan": "escalation_icu"
                    },
                    {
                        "_type": "DISPATCH_TASK",
                        "archetype_node_id": "openEHR-PROC-DISPATCH_TASK.lab_order.v1"
                    }
                ],
                "join_count": 2
            }
        }]
    })
}

fn check(instance: &Value) -> Vec<InstanceFinding> {
    let raw = ward_opt();
    InstanceChecker::from_raw(&raw, &PROC_2_0_RM).check(instance)
}

/// The members array of the conforming instance's only plan, for editing.
fn members(instance: &mut Value) -> &mut Vec<Value> {
    instance["plans"][0]["body"]["members"]
        .as_array_mut()
        .unwrap()
}

const GROUP: &str = "/plans[id2]/body[id3]";

fn finding(
    kind: FindingKind,
    instance_path: &str,
    constraint_path: &str,
) -> (FindingKind, String, String) {
    (kind, instance_path.to_owned(), constraint_path.to_owned())
}

fn located(findings: &[InstanceFinding]) -> Vec<(FindingKind, String, String)> {
    findings
        .iter()
        .map(|f| (f.kind, f.instance_path.clone(), f.constraint_path.clone()))
        .collect()
}

#[test]
fn a_conforming_work_plan_has_no_findings() {
    assert_eq!(check(&conforming()), Vec::new());
}

#[test]
fn a_definition_id_off_its_pattern_is_a_primitive_finding() {
    let mut instance = conforming();
    members(&mut instance)[0]["target_definition"]["value"] =
        json!("org.example.hospital::openEHR-PROC-WORK_PLAN.cardiac.v1.0.0");
    let findings = check(&instance);
    assert_eq!(
        located(&findings),
        vec![finding(
            FindingKind::Primitive,
            "/plans/0/body/members/0/target_definition/value",
            &format!("{GROUP}/members[id4]/target_definition[id5]/value"),
        )]
    );
}

#[test]
fn an_integer_outside_its_interval_is_a_primitive_finding() {
    let mut instance = conforming();
    instance["plans"][0]["body"]["join_count"] = json!(5);
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Primitive,
            "/plans/0/body/join_count",
            &format!("{GROUP}/join_count"),
        )]
    );
}

#[test]
fn a_second_hand_off_breaks_its_occurrences() {
    let mut instance = conforming();
    let hand_off = members(&mut instance)[0].clone();
    members(&mut instance).truncate(3);
    members(&mut instance).push(hand_off);
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Occurrences,
            "/plans/0/body/members",
            &format!("{GROUP}/members[id4]"),
        )]
    );
}

#[test]
fn a_fifth_member_breaks_the_cardinality() {
    let mut instance = conforming();
    members(&mut instance).push(json!({ "_type": "PERFORMABLE_TASK", "archetype_node_id": "id6" }));
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Cardinality,
            "/plans/0/body/members",
            &format!("{GROUP}/members"),
        )]
    );
}

#[test]
fn an_unknown_node_id_is_a_node_id_finding() {
    let mut instance = conforming();
    members(&mut instance)[1]["archetype_node_id"] = json!("id66");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::NodeId,
            "/plans/0/body/members/1/archetype_node_id",
            &format!("{GROUP}/members"),
        )]
    );
}

#[test]
fn an_archetype_the_slot_excludes_is_a_slot_finding() {
    let mut instance = conforming();
    members(&mut instance)[3]["archetype_node_id"] =
        json!("openEHR-PROC-DISPATCH_TASK.imaging_order.v1");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Slot,
            "/plans/0/body/members/3/archetype_node_id",
            &format!("{GROUP}/members[id7]"),
        )]
    );
}

#[test]
fn another_major_version_of_a_filler_is_an_archetype_root_finding() {
    let mut instance = conforming();
    members(&mut instance)[2]["archetype_node_id"] =
        json!("openEHR-PROC-SUB_PLAN_TASK.escalation.v2.0.0");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::ArchetypeRoot,
            "/plans/0/body/members/2/archetype_node_id",
            &format!("{GROUP}/members"),
        )]
    );
}

#[test]
fn a_filler_is_checked_against_its_own_archetype() {
    let mut instance = conforming();
    members(&mut instance)[2]["target_plan"] = json!("discharge");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Primitive,
            "/plans/0/body/members/2/target_plan",
            &format!("{GROUP}/members[id8.1]/target_plan"),
        )]
    );
}

#[test]
fn a_missing_mandatory_attribute_is_an_existence_finding() {
    let mut instance = conforming();
    members(&mut instance)[0]
        .as_object_mut()
        .unwrap()
        .remove("target_definition");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Existence,
            "/plans/0/body/members/0/target_definition",
            &format!("{GROUP}/members[id4]/target_definition"),
        )]
    );
}

#[test]
fn a_member_of_an_unconstrained_type_is_a_type_finding() {
    let mut instance = conforming();
    members(&mut instance)[1]["_type"] = json!("DECISION_TASK");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Type,
            "/plans/0/body/members/1",
            &format!("{GROUP}/members"),
        )]
    );
}

#[test]
fn findings_come_back_in_walk_order() {
    let mut instance = conforming();
    members(&mut instance)[0]["target_definition"]["value"] = json!("elsewhere");
    instance["plans"][0]["body"]["join_count"] = json!(9);
    let kinds: Vec<String> = check(&instance)
        .into_iter()
        .map(|f| f.instance_path)
        .collect();
    assert_eq!(
        kinds,
        vec![
            "/plans/0/body/members/0/target_definition/value".to_owned(),
            "/plans/0/body/join_count".to_owned(),
        ]
    );
}

#[test]
fn an_attribute_the_template_removes_is_an_existence_finding() {
    let mut instance = conforming();
    members(&mut instance)[0]["description"] = json!({ "_type": "DV_TEXT", "value": "to the ICU" });
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Existence,
            "/plans/0/body/members/0/description",
            &format!("{GROUP}/members[id4]/description"),
        )]
    );
}

#[test]
fn a_code_outside_its_value_set_is_a_primitive_finding() {
    let mut instance = conforming();
    members(&mut instance)[1]["priority"]["defining_code"]["code_string"] = json!("at7");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Primitive,
            "/plans/0/body/members/1/priority/defining_code",
            &format!("{GROUP}/members[id6]/priority[id9]/defining_code"),
        )]
    );
}

#[test]
fn a_duration_off_its_pattern_is_a_primitive_finding() {
    let mut instance = conforming();
    members(&mut instance)[1]["expected_duration"] = json!("P2D");
    assert_eq!(
        located(&check(&instance)),
        vec![finding(
            FindingKind::Primitive,
            "/plans/0/body/members/1/expected_duration",
            &format!("{GROUP}/members[id6]/expected_duration"),
        )]
    );
}
