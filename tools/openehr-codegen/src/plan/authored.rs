// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FerroHEALTH-authored BMM schemas of PROC Release-1.7.0 Task Planning and
//! CDS Release-2.0.1 GDL2 (`authored/bmm/`, #7361), and the modelling choices
//! each schema adds to the class tables of the specification text under
//! `docs/specs/openehr/PROC` and `docs/specs/openehr/CDS`, read with the
//! `FerroTASK` spec-text patches of each component's `patches/` applied.
//!
//! openEHR publishes no BMM for either component, so no openEHR spec governs
//! these schemas: our own design, checked by [`tests`] against the patched
//! class tables, every class and attribute, with each modelling choice named
//! here.

/// One authored schema and the vendored document its class tables come from.
pub(crate) struct AuthoredSchema {
    /// The authored BMM file, as the composition table names it.
    pub file: &'static str,
    /// The vendored component directory under `docs/specs/openehr/`.
    pub component: &'static str,
    /// The document directory under the component's `docs/`.
    pub document: &'static str,
    /// The modelling choices the schema adds to the document's class tables.
    pub corrections: &'static [Correction],
}

/// One modelling choice the schema adds to the patched class tables, with its
/// ground.
pub(crate) struct Correction {
    /// What the schema does.
    pub change: Change,
    /// Why, citing the vendored text.
    pub ground: &'static str,
    /// The `FerroTASK` issue that records the gap in the text behind the choice,
    /// if one does (FerroHEALTH/FerroTASK issue numbers, such as `FerroTASK #103`).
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
    /// A class no table carries, added by the schema with its ancestors and
    /// its attributes as name, mandatory and type.
    AddClass {
        class: &'static str,
        ancestors: &'static [&'static str],
        attributes: &'static [(&'static str, bool, &'static str)],
    },
}

/// The ground of every context-value generic parameter rename and bound.
const CONTEXT_VALUE_GROUND: &str = "PROC TP §5.2.1.2 `CONTEXT_VALUE<T>` types its values by \
    `EL_TYPE_DEF` descendants (LANG 1.0.0 `obsolete-elom`, the release the tables link); each \
    subclass table inherits `CONTEXT_VALUE` with no parameter and declares its own `TT`, so \
    the schema carries the one parameter `T` down the hierarchy";

/// One `RenameGenericParameter` and one `Bound` per context-value subclass.
macro_rules! context_tt {
    ($($class:literal),*) => {
        [$(
            Correction {
                change: Change::RenameGenericParameter { class: $class, from: "TT", to: "T" },
                ground: CONTEXT_VALUE_GROUND,
                errata: Some("FerroTASK #103"),
            },
            Correction {
                change: Change::Bound { class: $class, parameter: "T", bound: "EL_TYPE_DEF" },
                ground: CONTEXT_VALUE_GROUND,
                errata: Some("FerroTASK #103"),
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
        change: Change::DropAttribute {
            class: "SYSTEM_CALL",
            attribute: "definition",
        },
        ground: "TP §5.3.3.1 types `SYSTEM_CALL.definition` with the placeholder `@@`, which \
                 names no type",
        errata: Some("FerroTASK #103"),
    },
    Correction {
        change: Change::Bound {
            class: "CONTEXT_VALUE",
            parameter: "T",
            bound: "EL_TYPE_DEF",
        },
        ground: CONTEXT_VALUE_GROUND,
        errata: Some("FerroTASK #103"),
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
        errata: Some("FerroTASK #102"),
    },
    Correction {
        change: Change::ExportTable {
            class: "I_WORK_PLAN_MATERIALISED",
        },
        ground: "TP §11.4: the second pair of interface sections repeats the first; the UML \
                 export carries this class's own table",
        errata: Some("FerroTASK #102"),
    },
    Correction {
        change: Change::DropFunction {
            class: "I_TASK_PLAN_DEFINITION",
            function: "etc",
        },
        ground: "the export table of `I_TASK_PLAN_DEFINITION` lists `etc`, a placeholder",
        errata: Some("FerroTASK #102"),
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
        change: Change::AddClass {
            class: "REAL_CONSTANT",
            ancestors: &["CONSTANT"],
            attributes: &[("value", true, "Double")],
        },
        ground: "GDL2 §5.3.2 defines no real constant, while the §4.3.3 examples divide and \
                 multiply by decimal literals; BASE and LANG define no exact decimal type, so \
                 the inherited `name` holds the literal's exact spelling and `value` its \
                 nearest binary64 value, BASE 1.2.0 `Double`",
        errata: Some("FerroTASK #123"),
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
#[path = "authored_patches.rs"]
mod patches;

#[cfg(test)]
#[path = "authored_tables.rs"]
mod tests;
