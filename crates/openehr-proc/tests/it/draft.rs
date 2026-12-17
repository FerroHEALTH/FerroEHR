// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The PROC 2.0.0 draft's generated types (`draft::proc_2_0`, the `draft`
//! feature): the draft's worked sepsis screening plan, a work plan whose
//! decision task calls a CDS 3.0.0 decision module, the execution that runs it and a callback notification read through
//! the strict canonical-JSON codec and write back to the same document, as do the history events that carry a reassignment's
//! new owner and a change made before activation, and the reader refuses a
//! member the BMM does not declare.

use openehr_proc::draft::proc_2_0::definition::work_plan::WorkPlan;
use openehr_proc::draft::proc_2_0::execution::callback_notification::CallbackNotification;
use openehr_proc::draft::proc_2_0::execution::work_plan_execution::WorkPlanExecution;
use openehr_proc::draft::proc_2_0::history::execution_event::ExecutionEvent;
use serde_json::{Value, json};

/// The worked plan the PROC 2.0.0 draft publishes beside its schema, vendored
/// with it by `scripts/vendor/ferrotask-drafts.sh`.
const EXAMPLE: &str = include_str!(
    "../../../../tools/openehr-codegen/vendor/drafts/proc/examples/sepsis_screening.work_plan.json"
);

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

fn module_id() -> Value {
    json!({ "_type": "MODULE_ID", "value": "org.example::cha2ds2_vasc.v1.0.0" })
}

fn definition_id() -> Value {
    json!({ "_type": "DEFINITION_ID", "value": "org.example::openEHR-PROC-WORK_PLAN.af_review.v1.0.0" })
}

fn hier(value: &str) -> Value {
    json!({ "_type": "HIER_OBJECT_ID", "value": value })
}

/// A `LOCATABLE_REF` to an entry of a composition in the EHR.
fn entry(path: &str) -> Value {
    json!({ "_type": "LOCATABLE_REF", "namespace": "local", "type": "OBSERVATION",
            "id": { "_type": "OBJECT_VERSION_ID",
                    "value": "8849182c-82ad-4088-a07f-48ead4180515::example.org::1" },
            "path": path })
}

fn work_plan() -> Value {
    json!({
        "_type": "WORK_PLAN",
        "original_language": { "_type": "Terminology_code",
            "terminology_id": "ISO_639-1", "code_string": "en" },
        "definition_id": definition_id(),
        "name": text("Atrial fibrillation review"),
        "archetype_node_id": "id1",
        "subject_kind": "individual",
        "plans": [{
            "_type": "TASK_PLAN",
            "name": text("Review"),
            "archetype_node_id": "id2",
            "id": "review",
            "body": {
                "_type": "TASK_GROUP",
                "name": text("Steps"),
                "archetype_node_id": "id3",
                "id": "steps",
                "required": true,
                "ordering": "sequential",
                "join": "all",
                "members": [
                    {
                        "_type": "DECISION_TASK",
                        "name": text("Score stroke risk"),
                        "archetype_node_id": "id4",
                        "id": "score",
                        "required": true,
                        "call": { "_type": "DECISION_CALL",
                                  "module": module_id(),
                                  "result_variable": "risk" }
                    },
                    {
                        "_type": "PERFORMABLE_TASK",
                        "name": text("Discuss anticoagulation"),
                        "archetype_node_id": "id5",
                        "id": "discuss",
                        "required": false
                    }
                ]
            }
        }]
    })
}

/// `value` read as a `T` and written again.
fn written<T: serde::Serialize + serde::de::DeserializeOwned>(
    value: &Value,
) -> Result<Value, serde_json::Error> {
    serde_json::to_value(serde_json::from_value::<T>(value.clone())?)
}

#[test]
fn the_worked_plan_reads_and_writes_back_unchanged() {
    let value: Value = serde_json::from_str(EXAMPLE).expect("the vendored plan is JSON");
    assert_eq!(
        written::<WorkPlan>(&value).expect("the worked plan reads and writes"),
        value,
        "the worked plan writes back to the example"
    );
}

#[test]
fn a_work_plan_that_calls_a_decision_module_round_trips() {
    let value = work_plan();
    assert_eq!(
        written::<WorkPlan>(&value).expect("the work plan reads and writes"),
        value,
        "the work plan writes back unchanged"
    );
}

#[test]
fn a_work_plan_execution_round_trips() {
    let value = json!({
        "_type": "WORK_PLAN_EXECUTION",
        "uid": hier("0c4b7c3a-5a8e-4a87-9a0e-0b1d5f0f3c11"),
        "definition": definition_id(),
        "modules": [module_id()],
        "subject_kind": "individual",
        "subject": { "_type": "PARTY_SELF" },
        "time_zone": "Europe/Amsterdam",
        "based_on": [entry("/content[openEHR-EHR-INSTRUCTION.request.v1]")],
        "status": "active",
        "created_time": { "_type": "Iso8601_date_time", "value": "2026-12-10T09:30:00Z" },
        "history_head": hier("5f7d1e2a-3c4b-4d5e-8f90-a1b2c3d4e5f6")
    });
    assert_eq!(
        written::<WorkPlanExecution>(&value).expect("the execution reads and writes"),
        value,
        "the execution writes back unchanged"
    );
}

#[test]
fn a_callback_notification_round_trips() {
    let value = json!({
        "_type": "CALLBACK_NOTIFICATION",
        "correlation_id": "lab-1",
        "outcome": "completed",
        "time": { "_type": "Iso8601_date_time", "value": "2026-12-10T10:00:00Z" },
        "entries": [entry("/content[openEHR-EHR-OBSERVATION.lab_test_result.v1]")]
    });
    assert_eq!(
        written::<CallbackNotification>(&value).expect("the notification reads and writes"),
        value,
        "the notification writes back unchanged"
    );
}

/// A party identified by name only.
fn party(name: &str) -> Value {
    json!({ "_type": "PARTY_IDENTIFIED", "name": name })
}

#[test]
fn a_reassignment_carries_the_new_owner_in_its_change() {
    let value = json!({
        "_type": "ALLOCATION_EVENT",
        "sequence": 4,
        "time": { "_type": "Iso8601_date_time", "value": "2026-12-10T10:05:00Z" },
        "source": "performer",
        "actor": party("Charge nurse"),
        "target": hier("7a1c2d3e-4f50-4a61-8b72-c3d4e5f6a7b8"),
        "change": { "_type": "TASK_EXECUTION", "owner": party("Nurse B") },
        "kind": "reassigned",
        "owner_roles": [{ "_type": "DV_CODED_TEXT", "value": "Nurse",
                          "defining_code": { "_type": "CODE_PHRASE",
                                             "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                                             "code_string": "at1" } }]
    });
    let event = serde_json::from_value::<ExecutionEvent>(value.clone())
        .expect("the allocation event reads");
    assert!(
        matches!(event, ExecutionEvent::AllocationEvent(_)),
        "the reassignment reads as an allocation event"
    );
    assert_eq!(
        serde_json::to_value(event).expect("the allocation event writes"),
        value,
        "the allocation event writes back with its change and matched roles"
    );
}

#[test]
fn a_change_before_activation_is_a_record_event() {
    let value = json!({
        "_type": "RECORD_EVENT",
        "sequence": 2,
        "time": { "_type": "Iso8601_date_time", "value": "2026-12-10T09:35:00Z" },
        "source": "system",
        "target": hier("0c4b7c3a-5a8e-4a87-9a0e-0b1d5f0f3c11"),
        "change": {
            "_type": "WORK_PLAN_EXECUTION",
            "based_on": [entry("/content[openEHR-EHR-INSTRUCTION.request.v1]")],
            "timeline_origin": { "_type": "Iso8601_date_time", "value": "2026-12-11T08:00:00Z" }
        },
        "cleared": ["encounter"]
    });
    let event =
        serde_json::from_value::<ExecutionEvent>(value.clone()).expect("the record event reads");
    assert!(
        matches!(event, ExecutionEvent::RecordEvent(_)),
        "the change reads as the generic record event"
    );
    assert_eq!(
        serde_json::to_value(event).expect("the record event writes"),
        value,
        "the record event writes back unchanged"
    );
}

#[test]
fn the_reader_refuses_an_undeclared_member() {
    let mut value = work_plan();
    value["plans"][0]["body"]["members"][0]["call"]["modul"] = module_id();
    assert!(
        serde_json::from_value::<WorkPlan>(value).is_err(),
        "a misspelt call member is refused"
    );
    let mut value = work_plan();
    value["subject_knd"] = json!("group");
    assert!(
        serde_json::from_value::<WorkPlan>(value).is_err(),
        "an undeclared member is refused"
    );
}

#[test]
fn a_decision_move_is_no_proposal_kind_of_the_draft() {
    use openehr_proc::draft::proc_2_0::execution::proposal_kind::ProposalKind;
    assert_eq!(
        ProposalKind::from_wire("decision_move"),
        ProposalKind::Other("decision_move".to_owned()),
        "the draft dropped decision_move, so it reads as an out-of-set value"
    );
    assert!(
        ProposalKind::try_from("decision_move").is_err(),
        "the strict reader refuses decision_move"
    );
    for (wire, kind) in [
        ("enable", ProposalKind::Enable),
        ("choice", ProposalKind::Choice),
        ("exit", ProposalKind::Exit),
        ("trigger", ProposalKind::Trigger),
        ("data_absent", ProposalKind::DataAbsent),
        ("priority", ProposalKind::Priority),
        ("dispatch", ProposalKind::Dispatch),
    ] {
        assert_eq!(
            ProposalKind::try_from(wire),
            Ok(kind.clone()),
            "{wire} reads"
        );
        assert_eq!(kind.as_str(), wire, "{wire} writes back");
    }
}
