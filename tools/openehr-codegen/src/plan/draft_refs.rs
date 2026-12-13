// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference targets and boxed fields of the draft packages
//! (`plan::drafts`); `emit-rm-model` refuses a reference-typed draft attribute
//! without a target.

use crate::plan::overrides::RefTarget;

/// Every reference-typed attribute of the draft packages with its target, read
/// from the draft BMM's documentation or, for a vendored draft, from the class
/// tables of its specification text.
const DRAFT_REF_TARGETS: &[RefTarget] = &[
    RefTarget {
        class: "UPDATE_TASK_TRANSITION",
        attr: "entries",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc rule R1: \"Each `UPDATE_*` class is its event \
                   class without the attributes the service assigns\"; TASK_TRANSITION_EVENT.entries \
                   has target class `ENTRY`.",
    },
    RefTarget {
        class: "CREATE_WORK_PLAN_EXECUTION",
        attr: "based_on",
        target: Some("INSTRUCTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc CREATE_WORK_PLAN_EXECUTION.based_on: \"The \
                   authorising entries\", the `based_on` of the WORK_PLAN_EXECUTION it creates, \
                   target class `INSTRUCTION`.",
    },
    RefTarget {
        class: "CREATE_WORK_PLAN_EXECUTION",
        attr: "encounter",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc CREATE_WORK_PLAN_EXECUTION.encounter: the \
                   `encounter` of the WORK_PLAN_EXECUTION it creates, which has no target class.",
    },
    RefTarget {
        class: "PERFORMER_SPEC",
        attr: "organisation",
        target: Some("ORGANISATION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc PERFORMER_SPEC.organisation: \"The \
                   organisation; target class `ORGANISATION`.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION",
        attr: "encounter",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION.encounter: \"The \
                   encounter during which the work takes place (FHIR Task `encounter`); no target \
                   class, since the encounter is held outside openEHR.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION",
        attr: "based_on",
        target: Some("INSTRUCTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION.based_on: \"The \
                   `INSTRUCTION` or `ACTIVITY` entries that authorise the work; target class \
                   `INSTRUCTION`.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION",
        attr: "part_of",
        target: Some("TASK_EXECUTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION.part_of: \"The hand-off \
                   that started this execution; target class `TASK_EXECUTION`.\"",
    },
    RefTarget {
        class: "ITEM_EXECUTION",
        attr: "focus",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc ITEM_EXECUTION.focus: \"What the item acts \
                   on: for a task, evaluated from `TASK._focus_` when the execution is created; for \
                   an instance of a repeat with `instance_is_focus`, its element. No fixed target \
                   class: a `PARTY` for a patient focus, otherwise any object.\"",
    },
    RefTarget {
        class: "TASK_EXECUTION",
        attr: "entries",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc TASK_EXECUTION.entries: \"The EHR entries the \
                   task's performer committed; target class `ENTRY`.\"",
    },
    RefTarget {
        class: "TASK_EXECUTION",
        attr: "reported_entries",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc TASK_EXECUTION.reported_entries: \"The EHR \
                   entries the target of a dispatch task reported in its callbacks; target class \
                   `ENTRY`.\"",
    },
    RefTarget {
        class: "CONTEXT_VALUE",
        attr: "source",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc CONTEXT_VALUE.source: \"The EHR entry the \
                   value was read from, when there is one; target class `ENTRY`.\"",
    },
    RefTarget {
        class: "CALLBACK_NOTIFICATION",
        attr: "entries",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc CALLBACK_NOTIFICATION.entries: \"EHR entries \
                   the target committed; target class `ENTRY`.\"",
    },
    RefTarget {
        class: "TASK_TRANSITION_EVENT",
        attr: "entries",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc TASK_TRANSITION_EVENT.entries: \"EHR entries \
                   committed with the move; target class `ENTRY`.\"",
    },
    RefTarget {
        class: "CONTEXT_EVENT",
        attr: "source_entry",
        target: Some("ENTRY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc CONTEXT_EVENT.source_entry: \"The EHR entry \
                   the value was read from; target class `ENTRY`.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION_CREATED_EVENT",
        attr: "encounter",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION_CREATED_EVENT.encounter: \
                   \"As on the record; no target class.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION_CREATED_EVENT",
        attr: "based_on",
        target: Some("INSTRUCTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION_CREATED_EVENT.based_on: \
                   \"As on the record; target class `INSTRUCTION`.\"",
    },
    RefTarget {
        class: "WORK_PLAN_EXECUTION_CREATED_EVENT",
        attr: "part_of",
        target: Some("TASK_EXECUTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORK_PLAN_EXECUTION_CREATED_EVENT.part_of: \
                   \"As on the record; target class `TASK_EXECUTION`.\"",
    },
    RefTarget {
        class: "EXECUTION_UPDATED_EVENT",
        attr: "based_on",
        target: Some("INSTRUCTION"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc EXECUTION_UPDATED_EVENT.based_on: \"The new \
                   `based_on`; target class `INSTRUCTION`.\"",
    },
    RefTarget {
        class: "EXECUTION_UPDATED_EVENT",
        attr: "encounter",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc EXECUTION_UPDATED_EVENT.encounter: \"The new \
                   `encounter`; no target class.\"",
    },
    RefTarget {
        class: "ITEM_EXECUTION_CREATED_EVENT",
        attr: "focus",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc ITEM_EXECUTION_CREATED_EVENT.focus: \"As on \
                   the record; no fixed target class.\"",
    },
    RefTarget {
        class: "WORKLIST_FILTER",
        attr: "owner",
        target: Some("PARTY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORKLIST_FILTER.owner: \"Tasks owned by this \
                   party; target class `PARTY`.\"",
    },
    RefTarget {
        class: "WORKLIST_FILTER",
        attr: "subjects",
        target: Some("PARTY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORKLIST_FILTER.subjects: \"Tasks of \
                   executions for these subjects, or with these patients as focus; target class \
                   `PARTY`.\"",
    },
    RefTarget {
        class: "WORKLIST_ENTRY",
        attr: "focus",
        target: None,
        citation: "PROC 2.0.0-draft openehr_proc.adoc WORKLIST_ENTRY.focus: \"The task's focus; no \
                   fixed target class.\"",
    },
    RefTarget {
        class: "SUBSCRIPTION_FILTER",
        attr: "subjects",
        target: Some("PARTY"),
        citation: "PROC 2.0.0-draft openehr_proc.adoc SUBSCRIPTION_FILTER.subjects: \"Events of \
                   executions for these subjects; target class `PARTY`.\"",
    },
    RefTarget {
        class: "ACCESSOR",
        attr: "groups",
        target: Some("GROUP"),
        citation: "draft openehr_access_log_0.1.0.bmm.json ACCESSOR.groups: \"The demographic \
                   `GROUP` parties, such as care teams, whose membership the access relied on.\"",
    },
    RefTarget {
        class: "ACCESS_STORED_CARE_GROUND",
        attr: "carer",
        target: None,
        citation: "draft openehr_access_log_0.1.0.bmm.json ACCESS_STORED_CARE_GROUND.carer: \"The \
                   relationship's target: the accessor's `PERSON` or a `ROLE` it performs for \
                   `direct` and `self_declared`, the care team `GROUP` or the `ORGANISATION` unit \
                   for `team`.\" (several classes)",
    },
    RefTarget {
        class: "ACCESSED_ITEM",
        attr: "object",
        target: None,
        citation: "draft openehr_access_log_0.1.0.bmm.json ACCESSED_ITEM.object: \"Reference to \
                   the versioned object, `EHR_STATUS`, `EHR_ACCESS` or directory the item \
                   belongs to.\" (several classes)",
    },
    RefTarget {
        class: "ACCESS_ACTOR_SCOPE",
        attr: "party",
        target: None,
        citation: "draft openehr_access_control_0.1.0.bmm.json ACCESS_ACTOR_SCOPE.party: \"A party \
                   in the demographic service: a `PERSON` or `AGENT` matches itself; an \
                   `ORGANISATION` or `GROUP` matches every caller that acts for it\" (several \
                   classes)",
    },
    RefTarget {
        class: "ACCESS_DATA_SCOPE",
        attr: "objects",
        target: None,
        citation: "draft openehr_access_control_0.1.0.bmm.json ACCESS_DATA_SCOPE.objects: \
                   \"Individual versioned objects, such as one `VERSIONED_COMPOSITION`.\" \
                   (several classes)",
    },
    RefTarget {
        class: "ACCESS_LABEL",
        attr: "target",
        target: None,
        citation: "draft openehr_access_control_0.1.0.bmm.json ACCESS_LABEL.target: \"The \
                   versioned object the labels apply to.\" (any versioned object)",
    },
    RefTarget {
        class: "ACCESS_POLICY",
        attr: "controller",
        target: Some("ORGANISATION"),
        citation: "draft openehr_access_control_0.1.0.bmm.json ACCESS_POLICY.controller: \"The \
                   `ORGANISATION` whose policy this is, the controller of the data.\"",
    },
    RefTarget {
        class: "ACCESS_POLICY",
        attr: "team_targets",
        target: Some("ORGANISATION"),
        citation: "draft openehr_access_control_0.1.0.bmm.json ACCESS_POLICY.team_targets: \"The \
                   `ORGANISATION` units a care relationship may name as its target.\"",
    },
];

/// The target of the reference-typed draft attribute `class.attr`, if the
/// draft table names one.
pub(crate) fn draft_ref_target(class: &str, attr: &str) -> Option<&'static RefTarget> {
    DRAFT_REF_TARGETS
        .iter()
        .find(|r| r.class == class && r.attr == attr)
}

/// The optional draft attributes emitted as `Option<Box<T>>`, each with its
/// ground (#6075).
const DRAFT_BOXED_FIELDS: &[(&str, &str, &str)] = &[(
    "ACCESS_AUTHORISATION",
    "care",
    "draft openehr_access_log_0.1.0.bmm.json ACCESS_AUTHORISATION.care: set only on a \
     treatment relationship, of the several grounds every access log entry carries, and \
     about 700 bytes inline",
)];

/// Whether the draft attribute `class.attr` is emitted boxed.
pub(crate) fn boxes_draft_field(class: &str, attr: &str) -> bool {
    DRAFT_BOXED_FIELDS
        .iter()
        .any(|(boxed, field, _)| *boxed == class && *field == attr)
}

#[cfg(test)]
mod tests {
    use super::DRAFT_REF_TARGETS;

    #[test]
    fn no_draft_ref_target_shadows_another_table() {
        for r in DRAFT_REF_TARGETS {
            assert!(
                crate::plan::overrides::ref_target(r.class, r.attr).is_none(),
                "{}.{} is in the RM table too",
                r.class,
                r.attr
            );
            assert_eq!(
                DRAFT_REF_TARGETS
                    .iter()
                    .filter(|o| o.class == r.class && o.attr == r.attr)
                    .count(),
                1,
                "{}.{} twice",
                r.class,
                r.attr
            );
        }
    }
}
