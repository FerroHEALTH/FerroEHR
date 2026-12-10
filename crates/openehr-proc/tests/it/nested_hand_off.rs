// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! A chain of nested `HAND_OFF`s reads on the platform's default 2 MiB thread
//! stack in a debug build, up to the deepest chain `serde_json`'s recursion
//! limit admits, and a deeper one is refused rather than overflowing the
//! stack (#7425). A `WORK_PLAN` names its plans by `UID_BASED_ID`, so the
//! chain lives in the `TASK_PLAN` it references.

use openehr_base::nesting::MIN_RM_READ_STACK_BYTES;
use openehr_proc::v1_7::task_planning::definition::task_plan::TaskPlan;
use serde_json::{Value, json};

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A `TASK_PLAN` whose definition hands off to a plan `levels` deep.
fn chain(levels: usize) -> Value {
    let mut plan = json!({
        "_type": "TASK_PLAN",
        "name": text("leaf"),
        "archetype_node_id": "openEHR-EHR-TASK_PLAN.leaf.v1",
        "description": text("The last plan"),
        "definition": {
            "_type": "TASK_GROUP",
            "name": text("leaf group"),
            "archetype_node_id": "at0001",
            "description": text("Empty")
        }
    });
    for level in 0..levels {
        plan = json!({
            "_type": "TASK_PLAN",
            "name": text(&format!("plan {level}")),
            "archetype_node_id": "openEHR-EHR-TASK_PLAN.chain.v1",
            "description": text("Hands off"),
            "definition": {
                "_type": "TASK_GROUP",
                "name": text("group"),
                "archetype_node_id": "at0001",
                "description": text("One hand-off"),
                "members": [{
                    "_type": "DISPATCHABLE_TASK",
                    "name": text("hand off"),
                    "archetype_node_id": "at0002",
                    "description": text("To the next plan"),
                    "wait": false,
                    "action": {
                        "_type": "HAND_OFF",
                        "name": text("hand off"),
                        "archetype_node_id": "at0003",
                        "target": plan
                    }
                }]
            }
        });
    }
    plan
}

/// The number of hand-offs `plan` writes back.
fn depth(plan: &TaskPlan) -> usize {
    serde_json::to_string(plan)
        .expect("serialize")
        .matches(r#""_type":"HAND_OFF""#)
        .count()
}

/// Reads `levels` nested hand-offs on a thread of the platform default stack.
fn read_on_default_stack(levels: usize) -> Result<TaskPlan, String> {
    let body = chain(levels).to_string();
    std::thread::Builder::new()
        .stack_size(MIN_RM_READ_STACK_BYTES)
        .spawn(move || serde_json::from_str::<TaskPlan>(&body).map_err(|e| e.to_string()))
        .expect("spawn the reading thread")
        .join()
        .expect("the reading thread does not overflow its stack")
}

#[test]
fn twelve_nested_hand_offs_read_on_a_two_mib_stack() {
    let plan = read_on_default_stack(12).expect("a 12-level hand-off chain reads");
    assert_eq!(depth(&plan), 12);
}

#[test]
fn every_chain_serde_json_admits_reads_on_a_two_mib_stack_and_a_deeper_one_is_refused() {
    let mut levels = 12;
    let refused = loop {
        match read_on_default_stack(levels) {
            Ok(plan) => assert_eq!(depth(&plan), levels),
            Err(e) => break e,
        }
        levels += 1;
        assert!(
            levels <= 128,
            "serde_json admits a chain deeper than its recursion limit"
        );
    };
    assert!(
        refused.contains("recursion limit"),
        "{levels} levels: {refused}"
    );
}
