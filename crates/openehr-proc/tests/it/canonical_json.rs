// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! A `TASK_PLAN` with one performable Task and a notification record
//! round-trip through the emitted canonical-JSON impls, and an undeclared or
//! misspelt attribute name is refused.

use openehr_proc::v1_7::task_planning::definition::task_plan::TaskPlan;
use serde_json::{Value, json};

fn plan() -> Value {
    json!({
        "_type": "TASK_PLAN",
        "name": { "_type": "DV_TEXT", "value": "Chemotherapy cycle" },
        "archetype_node_id": "openEHR-EHR-TASK_PLAN.example.v1",
        "description": { "_type": "DV_TEXT", "value": "One cycle" },
        "definition": {
            "_type": "TASK_GROUP",
            "name": { "_type": "DV_TEXT", "value": "Cycle" },
            "archetype_node_id": "at0001",
            "description": { "_type": "DV_TEXT", "value": "The cycle" },
            "members": [{
                "_type": "PERFORMABLE_TASK",
                "name": { "_type": "DV_TEXT", "value": "Give drug" },
                "archetype_node_id": "at0002",
                "description": { "_type": "DV_TEXT", "value": "Administer" },
                "action": {
                    "_type": "DEFINED_ACTION",
                    "name": { "_type": "DV_TEXT", "value": "Administration" },
                    "archetype_node_id": "at0003"
                }
            }]
        }
    })
}

#[test]
fn a_task_plan_round_trips() {
    let value = plan();
    let read: TaskPlan = serde_json::from_value(value.clone()).expect("the Task Plan reads");
    assert_eq!(
        serde_json::to_value(&read).expect("the Task Plan writes"),
        value
    );
}

#[test]
fn an_undeclared_attribute_is_refused() {
    let mut value = plan();
    value["guideline_stepp"] = json!("1");
    assert!(serde_json::from_value::<TaskPlan>(value).is_err());
}

#[test]
fn a_notification_record_reads_and_writes_receiver_and_refuses_reciever() {
    use openehr_proc::v1_7::task_planning::history::task_notification_record::TaskNotificationRecord;
    let value = json!({
        "_type": "TASK_NOTIFICATION_RECORD",
        "receiver": {
            "_type": "PARTY_SELF"
        },
        "receiver_task_plan": "plan-2",
        "details": { "channel": "pager" }
    });
    let read: TaskNotificationRecord =
        serde_json::from_value(value.clone()).expect("the record reads");
    assert_eq!(read.receiver_task_plan, "plan-2");
    assert_eq!(
        serde_json::to_value(&read).expect("the record writes"),
        value
    );
    let mut misspelt = value;
    let party = misspelt["receiver"].take();
    misspelt["reciever"] = party;
    assert!(serde_json::from_value::<TaskNotificationRecord>(misspelt).is_err());
}
