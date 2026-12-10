// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference targets of the FerroHEALTH-authored PROC and CDS schemas
//! (`authored/bmm/`), read from the PROC class text; `emit-rm-model` refuses
//! a reference-typed attribute without one.

use crate::plan::overrides::RefTarget;

/// Every reference-typed attribute the authored schemas declare, with the
/// class it points to where the PROC class text names one.
const AUTHORED_REF_TARGETS: &[RefTarget] = &[
    RefTarget {
        class: "ORDER_REF",
        attr: "order_ref",
        target: None,
        citation: "PROC 1.7.0 docs/UML/classes/order_ref.adoc ORDER_REF.order_ref: \"EHR system \
                   order reference. When referencing an openEHR order, this will be a reference \
                   to the initial Instruction defining the order.\" (an order of any system)",
    },
    RefTarget {
        class: "RESOURCE_PARTICIPATION",
        attr: "external_ref",
        target: None,
        citation: "PROC 1.7.0 docs/UML/classes/resource_participation.adoc \
                   RESOURCE_PARTICIPATION.external_ref: \"Reference to resource, e.g. in \
                   scheduling or other system.\" (an object of another system)",
    },
    RefTarget {
        class: "TASK_ACTION",
        attr: "instruction_activity",
        target: Some("ACTIVITY"),
        citation: "PROC 1.7.0 docs/UML/classes/task_action.adoc TASK_ACTION.instruction_activity: \
                   \"Optional reference back to the `ACTIVITY` of an `INSTRUCTION` that generated \
                   this `TASK`.\"",
    },
    RefTarget {
        class: "TASK_EVENT_RECORD",
        attr: "entry_instances",
        target: Some("ENTRY"),
        citation: "PROC 1.7.0 docs/UML/classes/task_event_record.adoc \
                   TASK_EVENT_RECORD.entry_instances: \"Forward references to Entry (e.g. \
                   `ACTION`, `OBSERVATION` etc) that was recorded as a result of this Task being \
                   performed.\"",
    },
    RefTarget {
        class: "WORK_PLAN",
        attr: "care_plan",
        target: None,
        citation: "PROC 1.7.0 docs/UML/classes/work_plan.adoc WORK_PLAN.care_plan: \"Care plan in \
                   EHR from which this Work Plan is derived, if any.\" (no class named)",
    },
];

/// The target of the reference-typed authored attribute `class.attr`, if the
/// table names one.
pub(crate) fn authored_ref_target(class: &str, attr: &str) -> Option<&'static RefTarget> {
    AUTHORED_REF_TARGETS
        .iter()
        .find(|r| r.class == class && r.attr == attr)
}
