// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FerroHEALTH-authored BMM schemas of PROC Release-1.7.0 Task Planning and
//! CDS Release-2.0.1 GDL2 (`authored/bmm/`, #7361), and every point where each
//! departs from the class tables of the vendored specification text under
//! `docs/specs/openehr/PROC` and `docs/specs/openehr/CDS`.
//!
//! openEHR publishes no BMM for either component, so no openEHR spec governs
//! these schemas: our own design, checked by [`tests`] against the class
//! tables, every class and attribute, with each difference named here.

/// One authored schema and the vendored document its class tables come from.
pub(crate) struct AuthoredSchema {
    /// The authored BMM file, as the composition table names it.
    pub file: &'static str,
    /// The vendored component directory under `docs/specs/openehr/`.
    pub component: &'static str,
    /// The document directory under the component's `docs/`.
    pub document: &'static str,
    /// The departures from the document's class tables.
    pub corrections: &'static [Correction],
}

/// One departure from the class tables, or one table fact an erratum
/// questions that the schema keeps, with its ground.
pub(crate) struct Correction {
    /// What the schema does.
    pub change: Change,
    /// Why, citing the vendored text.
    pub ground: &'static str,
    /// The `FerroTASK` errata that record the defect, if one does: the ids of
    /// its `docs/profile/errata.yaml`, such as `FerroTASK ERR-TP-006`.
    pub errata: Option<&'static str>,
}

/// The kind of a [`Correction`].
pub(crate) enum Change {
    /// A class the document's tables carry under another name.
    RenameClass {
        from: &'static str,
        to: &'static str,
    },
    /// A class whose table the document does not include, modelled from the
    /// UML export's table of the same release.
    ExportTable { class: &'static str },
    /// An attribute the table carries under another name.
    RenameAttribute {
        class: &'static str,
        from: &'static str,
        to: &'static str,
    },
    /// An attribute of the table the schema leaves out.
    DropAttribute {
        class: &'static str,
        attribute: &'static str,
    },
    /// A generic parameter the table names differently.
    RenameGenericParameter {
        class: &'static str,
        from: &'static str,
        to: &'static str,
    },
    /// A generic parameter bound the tables do not state.
    Bound {
        class: &'static str,
        parameter: &'static str,
        bound: &'static str,
    },
    /// A function of the table the schema leaves out.
    DropFunction {
        class: &'static str,
        function: &'static str,
    },
    /// A function the table names differently.
    RenameFunction {
        class: &'static str,
        from: &'static str,
        to: &'static str,
    },
    /// A function result type the table spells differently.
    RetypeResult {
        class: &'static str,
        function: &'static str,
        from: &'static str,
        to: &'static str,
    },
    /// A table attribute an erratum questions, kept as the table has it.
    KeepAttribute {
        class: &'static str,
        attribute: &'static str,
        type_name: &'static str,
    },
    /// A table class an erratum questions, kept as the table has it, with its
    /// attribute count.
    KeepClass {
        class: &'static str,
        attributes: usize,
    },
    /// A class no table carries, added by the schema with its ancestors and
    /// its attributes as name, mandatory and type.
    AddClass {
        class: &'static str,
        ancestors: &'static [&'static str],
        attributes: &'static [(&'static str, bool, &'static str)],
    },
    /// An enumeration an erratum questions, kept with the table's literals.
    KeepLiterals {
        class: &'static str,
        literals: &'static [&'static str],
    },
}

/// The ground of every context-value generic parameter rename and bound.
const CONTEXT_VALUE_GROUND: &str = "PROC TP §5.2.1.2 `CONTEXT_VALUE<T>` types its values by \
    `EXPR_TYPE_DEF` descendants, the class `PARAMETER_DEF.type` names `EL_TYPE_DEF` (LANG \
    1.0.0 `obsolete-elom`, the release the tables link); the subclasses' `TT` is the UML \
    export's name for the same parameter, which a BMM ancestor carries unbound";

/// One `RenameGenericParameter` and one `Bound` per context-value subclass.
macro_rules! context_tt {
    ($($class:literal),*) => {
        [$(
            Correction {
                change: Change::RenameGenericParameter { class: $class, from: "TT", to: "T" },
                ground: CONTEXT_VALUE_GROUND,
                errata: Some("FerroTASK ERR-TP-019"),
            },
            Correction {
                change: Change::Bound { class: $class, parameter: "T", bound: "EL_TYPE_DEF" },
                ground: CONTEXT_VALUE_GROUND,
                errata: Some("FerroTASK ERR-TP-019"),
            },
        )*]
    };
}

/// The context-value parameter corrections.
static CONTEXT_CORRECTIONS: [Correction; 14] = context_tt!(
    "CONTEXT_CONSTANT",
    "CONTEXT_EXPRESSION",
    "CONTEXT_VARIABLE",
    "EXTERNAL_VARIABLE",
    "EVENT_VARIABLE",
    "CONTINUOUS_EVENT_VARIABLE",
    "LOCAL_VARIABLE"
);

/// The PROC Release-1.7.0 Task Planning corrections that are not
/// context-value parameter renames.
const PROC_CORRECTIONS: &[Correction] = &[
    Correction {
        change: Change::RenameClass {
            from: "EVENT",
            to: "TP_EVENT",
        },
        ground: "TP §6.9.6.8 `EVENT` and RM 1.1.0 `EVENT<T>` share a name, and a BMM schema \
                 merged with its includes holds one class per name (LANG 1.0.0 \
                 `BMM_SCHEMA.class_definitions: Hash<String, BMM_CLASS>`); the TP class is \
                 abstract, so no instance carries the name",
        errata: None,
    },
    Correction {
        change: Change::RenameAttribute {
            class: "TASK_NOTIFICATION_RECORD",
            from: "reciever",
            to: "receiver",
        },
        ground: "TP §10.2.5 spells the attribute `reciever`, a misspelling of `receiver` that \
                 FerroTASK patches in the text; the schema and the wire carry `receiver` only",
        errata: Some("FerroTASK ERR-TP-006"),
    },
    Correction {
        change: Change::DropAttribute {
            class: "SYSTEM_CALL",
            attribute: "definition",
        },
        ground: "TP §5.3.3.1 types `SYSTEM_CALL.definition` with the placeholder `@@`, which \
                 names no type",
        errata: Some("FerroTASK ERR-TP-005"),
    },
    Correction {
        change: Change::Bound {
            class: "CONTEXT_VALUE",
            parameter: "T",
            bound: "EL_TYPE_DEF",
        },
        ground: CONTEXT_VALUE_GROUND,
        errata: Some("FerroTASK ERR-TP-019"),
    },
    Correction {
        change: Change::Bound {
            class: "TASK",
            parameter: "TA",
            bound: "TASK_ACTION",
        },
        ground: "TP §6.4.1 and §6.5: a Task's `action` is a `TASK_ACTION`",
        errata: None,
    },
    Correction {
        change: Change::Bound {
            class: "DISPATCHABLE_TASK",
            parameter: "TA",
            bound: "DISPATCHABLE_ACTION",
        },
        ground: "TP §6.4.1 and §6.5: a dispatchable Task carries a `DISPATCHABLE_ACTION`",
        errata: None,
    },
    Correction {
        change: Change::Bound {
            class: "PERFORMABLE_TASK",
            parameter: "TA",
            bound: "PERFORMABLE_ACTION",
        },
        ground: "TP §6.4.1 and §6.5: a performable Task carries a `PERFORMABLE_ACTION`",
        errata: None,
    },
    Correction {
        change: Change::Bound {
            class: "EVENT_WAIT",
            parameter: "P",
            bound: "TP_EVENT",
        },
        ground: "TP §6.9.3.1 and §6.9.6.2: every `EVENT_WAIT` subclass redefines `event` to an `EVENT` \
                 descendant",
        errata: None,
    },
    Correction {
        change: Change::ExportTable {
            class: "I_TASK_PLAN_DEFINITION",
        },
        ground: "TP §11.4.3 and §11.4.4 repeat the `I_WORK_PLAN_DEFINITION` and \
                 `I_TASK_PLAN_MATERIALISED` tables, and `I_WORK_PLAN_DEFINITION.plan()` \
                 returns this class, which only the UML export's table defines",
        errata: Some("FerroTASK ERR-TP-004"),
    },
    Correction {
        change: Change::ExportTable {
            class: "I_WORK_PLAN_MATERIALISED",
        },
        ground: "TP §11.4: the second pair of interface sections repeats the first; the UML \
                 export carries this class's own table",
        errata: Some("FerroTASK ERR-TP-004"),
    },
    Correction {
        change: Change::DropFunction {
            class: "I_TASK_PLAN_DEFINITION",
            function: "etc",
        },
        ground: "the export table of `I_TASK_PLAN_DEFINITION` lists `etc`, a placeholder",
        errata: Some("FerroTASK ERR-TP-004"),
    },
    Correction {
        change: Change::RenameFunction {
            class: "I_TASK_PLAN_DEFINITION",
            from: "link_perfomed_action",
            to: "link_performed_action",
        },
        ground: "the export table of `I_TASK_PLAN_DEFINITION` misspells `performed`",
        errata: Some("FerroTASK ERR-TP-020"),
    },
    Correction {
        change: Change::ExportTable {
            class: "M_CALENDAR",
        },
        ground: "TP §9.2.1 `M_WORK_PLAN.calendar` names it; only the UML export carries its table",
        errata: None,
    },
    Correction {
        change: Change::ExportTable {
            class: "M_CALLBACK",
        },
        ground: "TP §9.2.2 `M_TASK_PLAN.pending_callbacks` names it; only the UML export \
                 carries its table",
        errata: None,
    },
    Correction {
        change: Change::ExportTable {
            class: "M_PLAN_DATA_CONTEXT",
        },
        ground: "TP §9.2.1 `M_WORK_PLAN.context` names it; only the UML export carries its \
                 table",
        errata: None,
    },
    Correction {
        change: Change::ExportTable {
            class: "M_TIMELINE",
        },
        ground: "TP §9.2.1 `M_WORK_PLAN.timeline` names it; only the UML export carries its \
                 table",
        errata: None,
    },
    Correction {
        change: Change::ExportTable {
            class: "VALUE_SNAPSHOT",
        },
        ground: "TP §5.2.1.9 `STATE_VARIABLE.history` names it; the PROC Decision Language \
                 document includes its table, the TP document does not",
        errata: None,
    },
    Correction {
        change: Change::KeepAttribute {
            class: "DECISION_GROUP",
            attribute: "value",
            type_name: "CONTEXT_EXPRESSION",
        },
        ground: "TP §7.1.3 evaluates `DECISION_GROUP.test`; the §6.7.5.6 table has `value`",
        errata: Some("FerroTASK ERR-TP-002"),
    },
    Correction {
        change: Change::KeepClass {
            class: "TASK_PLAN_EXECUTION_HISTORY",
            attributes: 2,
        },
        ground: "TP §8.1.1 and §10.1 name `EXECUTION_HISTORY`; the §10.2.1 table is \
                 `TASK_PLAN_EXECUTION_HISTORY`",
        errata: Some("FerroTASK ERR-TP-003"),
    },
    Correction {
        change: Change::KeepClass {
            class: "EXECUTION_RULE",
            attributes: 0,
        },
        ground: "TP §6.3.7.4 `EXECUTION_RULE` has no attributes",
        errata: Some("FerroTASK ERR-TP-010"),
    },
    Correction {
        change: Change::KeepAttribute {
            class: "PARAMETER_DEF",
            attribute: "type",
            type_name: "EL_TYPE_DEF",
        },
        ground: "TP §5.2 names `EXPR_TYPE_DEF`; the §5.3.3.2 table's `EL_TYPE_DEF` resolves in \
                 LANG 1.0.0 `obsolete-elom`, the release its link names",
        errata: Some("FerroTASK ERR-TP-019"),
    },
    Correction {
        change: Change::KeepLiterals {
            class: "TASK_LIFECYCLE",
            literals: &[
                "planned",
                "available",
                "cancelled",
                "abandoned",
                "underway",
                "suspended",
                "completed",
            ],
        },
        ground: "TP §7.3 and §6.2.3.2 name an initial state the §6.2.3.1 enumeration lacks, \
                 and its transitions exist only in Figure 13",
        errata: Some("FerroTASK ERR-TP-001, ERR-TP-007"),
    },
];

/// The CDS Release-2.0.1 GDL2 corrections.
const CDS_CORRECTIONS: &[Correction] = &[
    Correction {
        change: Change::RenameClass {
            from: "ELEMENT",
            to: "GDL2_ELEMENT",
        },
        ground: "GDL2 §5.2.2.5 `ELEMENT` and RM 1.1.0 `ELEMENT` share a name, and a BMM schema \
                 merged with its includes holds one class per name (LANG 1.0.0 \
                 `BMM_SCHEMA.class_definitions: Hash<String, BMM_CLASS>`)",
        errata: None,
    },
    Correction {
        change: Change::RenameAttribute {
            class: "DATA_BINDING",
            from: "bindings",
            to: "elements",
        },
        ground: "GDL2 §5.2.2.4 names `DATA_BINDING.bindings`, while every example of the \
                 release (`docs/GDL2/examples/`) carries `elements`",
        errata: Some("FerroTASK ERR-GDL2-002"),
    },
    Correction {
        change: Change::RetypeResult {
            class: "TERMINOLOGY",
            function: "has_terminology",
            from: "boolean",
            to: "Boolean",
        },
        ground: "GDL2 §5.4.2.1 types the result `boolean`, which BASE does not define; the \
                 sibling `has_language` has `Boolean`",
        errata: Some("FerroTASK ERR-GDL2-026"),
    },
    Correction {
        change: Change::RetypeResult {
            class: "TERMINOLOGY",
            function: "has_term_code",
            from: "boolean",
            to: "Boolean",
        },
        ground: "GDL2 §5.4.2.1 types the result `boolean`, which BASE does not define; the \
                 sibling `has_language` has `Boolean`",
        errata: Some("FerroTASK ERR-GDL2-026"),
    },
    Correction {
        change: Change::KeepClass {
            class: "RULE",
            attributes: 4,
        },
        ground: "GDL2 §5.2.2.3, §4.3.5 and the `RULE` description disagree on what a `when` \
                 reads, a semantic point the class structure leaves open",
        errata: Some("FerroTASK ERR-GDL2-004"),
    },
    Correction {
        change: Change::AddClass {
            class: "REAL_CONSTANT",
            ancestors: &["CONSTANT"],
            attributes: &[("value", true, "Double")],
        },
        ground: "GDL2 §5.3.2 defines no real constant, while the §4.3.3 examples divide and \
                 multiply by decimal literals; BASE and LANG define no exact decimal type, so \
                 the inherited `name` holds the literal's exact spelling and `value` its \
                 nearest binary64 value, BASE 1.2.0 `Double`",
        errata: Some("FerroTASK ERR-GDL2-009"),
    },
];

/// The two authored schemas.
pub(crate) const AUTHORED: [AuthoredSchema; 2] = [
    AuthoredSchema {
        file: crate::plan::composition::PROC17_BMM,
        component: "PROC",
        document: "task_planning",
        corrections: PROC_CORRECTIONS,
    },
    AuthoredSchema {
        file: crate::plan::composition::CDS201_BMM,
        component: "CDS",
        document: "GDL2",
        corrections: CDS_CORRECTIONS,
    },
];

/// Every correction of `schema`, the context-value parameter renames included.
pub(crate) fn corrections(schema: &AuthoredSchema) -> Vec<&'static Correction> {
    let mut out: Vec<&'static Correction> = schema.corrections.iter().collect();
    if schema.component == "PROC" {
        out.extend(CONTEXT_CORRECTIONS.iter());
    }
    out
}

#[cfg(test)]
#[path = "authored_tables.rs"]
mod tests;
