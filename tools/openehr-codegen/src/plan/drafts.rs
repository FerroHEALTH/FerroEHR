// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The draft-module table: FerroEHR-local BMM schemas that are no openEHR
//! release, each emitted as one module under the `draft` module of the openEHR
//! crate it extends, behind its `draft` feature, with no prelude or
//! `Generation`.
//!
//! No openEHR spec governs where a draft package is generated: our own design
//! (#5124, #5540).

use crate::analyze::reemit::widened_bound_fields;
use crate::analyze::{External, Model, emittable_specs};
use crate::load::bmm::BmmSchema;
use crate::plan::composition::{DepGeneration, external_index, generation_dep_schemas, lookup};
use crate::plan::overrides::RefTarget;
use crate::render::emit::type_module_path;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The root a row's `file` is relative to: this tool's directory. FerroEHR's
/// own drafts live under `draft/bmm/`, the drafts other FerroHEALTH
/// repositories publish are vendored under `vendor/drafts/`.
const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// The module every draft package of a crate is emitted under, inside the
/// crate's `src/`, and the cargo feature that compiles it.
pub(crate) const MODULE: &str = "draft";

/// One draft BMM schema and the crate module it is emitted into.
pub(crate) struct DraftModule {
    /// The draft BMM file, relative to [`ROOT`].
    pub file: &'static str,
    /// The receiving openEHR crate's name, which decides the SPDX header.
    pub crate_name: &'static str,
    /// The receiving crate's directory, relative to the workspace root.
    pub crate_dir: &'static str,
    /// The package module the draft is emitted as, under [`MODULE`].
    pub package: &'static str,
    /// The schema ids the draft must declare in its `includes`, exactly.
    pub includes: &'static [&'static str],
    /// Dependency generations merged (in order, before the draft) into the
    /// resolution model; last-wins on a name collision.
    pub model_deps: &'static [DepGeneration],
    /// Dependency generations whose exported names resolve the draft's
    /// references, first match wins.
    pub prelude_deps: &'static [DepGeneration],
    /// The packages of the other rows whose drafts this one includes, merged
    /// after the dependency generations and resolved after them, in order.
    pub draft_deps: &'static [&'static str],
    /// The module's doc comment, emitted into its `mod.rs`.
    pub doc: &'static str,
}

impl DraftModule {
    /// The draft's Rust module path inside its crate (`draft::access_log`).
    pub(crate) fn module_path(&self) -> String {
        format!("{MODULE}::{}", self.package)
    }

    /// The draft's module directory inside its crate's `src/`
    /// (`draft/access_log`).
    pub(crate) fn module_dir(&self) -> String {
        format!("{MODULE}/{}", self.package)
    }
}

/// The feature-gated declaration of [`MODULE`] the generated `lib.rs` of
/// `crate_name` carries when it receives at least one draft, else nothing.
pub(crate) fn lib_declaration(crate_name: &str) -> String {
    if DRAFTS.iter().any(|d| d.crate_name == crate_name) {
        format!("#[cfg(feature = \"{MODULE}\")]\npub mod {MODULE};\n")
    } else {
        String::new()
    }
}

/// Refuses a row whose target is not an openEHR crate under `crates/`.
///
/// # Errors
/// Returns an error naming the row when its crate is not an `openehr-*` crate
/// or its directory is not that crate's `crates/` directory.
pub(crate) fn check_target(draft: &DraftModule) -> Result<(), String> {
    if !draft.crate_name.starts_with("openehr-")
        || draft.crate_dir != format!("crates/{}", draft.crate_name)
    {
        return Err(format!(
            "draft {}: targets {} ({}); a draft is generated into an openEHR crate \
             under crates/, never into an application crate",
            draft.file, draft.crate_name, draft.crate_dir
        ));
    }
    Ok(())
}

/// The dependency generations every draft that includes `openehr_rm_1.2.0`
/// merges into its resolution model: BASE 1.3.0, then RM 1.2.0.
const RM_1_2_MODEL_DEPS: &[DepGeneration] = &[
    DepGeneration {
        key: "base",
        generation: "v1_3",
    },
    DepGeneration {
        key: "rm",
        generation: "v1_2",
    },
];

/// The dependency generations whose exported names resolve the references of
/// a draft that includes `openehr_rm_1.2.0`: RM 1.2.0 first, then BASE 1.3.0.
const RM_1_2_PRELUDE_DEPS: &[DepGeneration] = &[
    DepGeneration {
        key: "rm",
        generation: "v1_2",
    },
    DepGeneration {
        key: "base",
        generation: "v1_3",
    },
];

/// The dependency generations of a draft whose resource classes are BASE
/// 1.3.0's: RM 1.2.0 first, so BASE wins the merge of the five classes both
/// declare.
///
/// NOTE: RM 1.2.0 `docs/common/master08-resource_package.adoc` keeps its
/// resource package "only while needed by AOM 1.4 based archetypes and tools".
const BASE_RESOURCE_MODEL_DEPS: &[DepGeneration] = &[
    DepGeneration {
        key: "rm",
        generation: "v1_2",
    },
    DepGeneration {
        key: "base",
        generation: "v1_3",
    },
];

/// The prelude of a draft whose resource classes are BASE 1.3.0's: BASE
/// first, so `AUTHORED_RESOURCE` and its closure name the BASE types.
const BASE_RESOURCE_PRELUDE_DEPS: &[DepGeneration] = &[
    DepGeneration {
        key: "base",
        generation: "v1_3",
    },
    DepGeneration {
        key: "rm",
        generation: "v1_2",
    },
];

/// The module doc of a draft package that includes `openehr_rm_1.2.0`.
macro_rules! rm_1_2_draft_doc {
    ($title:literal, $package:literal, $file:literal) => {
        concat!(
            "The draft openEHR ",
            $title,
            " (`",
            $package,
            "` 0.1.0), generated from its FerroEHR-local BMM `tools/openehr-codegen/",
            $file,
            "`.\n\nA draft change proposal, no openEHR release. Its classes resolve against RM \
             1.2.0 and BASE 1.3.0."
        )
    };
}

/// The module doc of a FerroHEALTH draft vendored from `FerroTASK`.
macro_rules! ferrotask_draft_doc {
    ($title:literal, $file:literal, $resolves:literal) => {
        concat!(
            "The FerroHEALTH ",
            $title,
            " draft, no openEHR release.\n\nGenerated from its BMM `tools/openehr-codegen/",
            $file,
            "`, vendored from FerroTASK by `scripts/vendor/ferrotask-drafts.sh`. Its classes \
             resolve against ",
            $resolves,
            " and name every class of another crate by its published path."
        )
    };
}

/// The draft access log (`docs/specifications/access-log`) and draft access
/// control (#5487), emitted into `openehr-rm`, then the FerroHEALTH CDS 3.0.0
/// and PROC 2.0.0 drafts `FerroTASK` publishes, emitted into `openehr-cds` and
/// `openehr-proc`.
pub(crate) const DRAFTS: &[DraftModule] = &[
    DraftModule {
        file: "draft/bmm/openehr_access_log_0.1.0.bmm.json",
        crate_name: "openehr-rm",
        crate_dir: "crates/openehr-rm",
        package: "access_log",
        includes: &["openehr_rm_1.2.0"],
        model_deps: RM_1_2_MODEL_DEPS,
        prelude_deps: RM_1_2_PRELUDE_DEPS,
        draft_deps: &[],
        doc: rm_1_2_draft_doc!(
            "access log",
            "org.openehr.rm.access_log",
            "draft/bmm/openehr_access_log_0.1.0.bmm.json"
        ),
    },
    DraftModule {
        file: "draft/bmm/openehr_access_control_0.1.0.bmm.json",
        crate_name: "openehr-rm",
        crate_dir: "crates/openehr-rm",
        package: "access_control",
        includes: &["openehr_rm_1.2.0"],
        model_deps: RM_1_2_MODEL_DEPS,
        prelude_deps: RM_1_2_PRELUDE_DEPS,
        draft_deps: &[],
        doc: rm_1_2_draft_doc!(
            "access control",
            "org.openehr.rm.access_control",
            "draft/bmm/openehr_access_control_0.1.0.bmm.json"
        ),
    },
    DraftModule {
        file: "vendor/drafts/cds/openehr_cds_3.0.0-draft.bmm.json",
        crate_name: "openehr-cds",
        crate_dir: "crates/openehr-cds",
        package: "cds_3_0",
        includes: &["openehr_rm_1.2.0"],
        // NOTE: CDS 3.0.0-draft master12-serialisation.adoc: of the two
        // `AUTHORED_RESOURCE` classes "the RM 1.2.0 class applies".
        model_deps: RM_1_2_MODEL_DEPS,
        prelude_deps: RM_1_2_PRELUDE_DEPS,
        draft_deps: &[],
        doc: ferrotask_draft_doc!(
            "openEHR Decision Modules (CDS 3.0.0-draft)",
            "vendor/drafts/cds/openehr_cds_3.0.0-draft.bmm.json",
            "RM 1.2.0 and BASE 1.3.0"
        ),
    },
    DraftModule {
        file: "vendor/drafts/proc/openehr_proc_2.0.0-draft.bmm.json",
        crate_name: "openehr-proc",
        crate_dir: "crates/openehr-proc",
        package: "proc_2_0",
        includes: &[
            "openehr_base_1.3.0",
            "openehr_rm_1.2.0",
            "openehr_cds_3.0.0-draft",
        ],
        // NOTE: PROC 2.0.0-draft openehr_proc.adoc §The computable form: where
        // BASE and RM both define a name, "the BASE class applies".
        model_deps: BASE_RESOURCE_MODEL_DEPS,
        prelude_deps: BASE_RESOURCE_PRELUDE_DEPS,
        draft_deps: &["cds_3_0"],
        doc: ferrotask_draft_doc!(
            "openEHR Task Planning (PROC 2.0.0-draft)",
            "vendor/drafts/proc/openehr_proc_2.0.0-draft.bmm.json",
            "RM 1.2.0, BASE 1.3.0 and the CDS 3.0.0 draft"
        ),
    },
];

/// Every reference-typed attribute of the draft packages with its target, read
/// from the draft BMM's documentation or, for a vendored draft, from the class
/// tables of its specification text.
const DRAFT_REF_TARGETS: &[RefTarget] = &[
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

/// A draft resolved into its schema, resolution model and reference index.
pub(crate) struct ComposedDraft {
    /// The draft's own schema.
    pub schema: BmmSchema,
    /// The merged resolution model: the dependency generations, the drafts it
    /// includes, then the draft.
    pub model: Model,
    /// The schemas merged before the draft: the dependency generations'
    /// (`model_deps`, in order), then each included draft's own.
    pub dep_schemas: Vec<BmmSchema>,
    /// The full-path index resolving the draft's references to the published
    /// generations and the included drafts.
    pub external: External,
    /// The upstream classes another crate defines, which the draft names by
    /// their published path and never re-emits.
    pub bound: BTreeSet<String>,
}

/// The row whose `package` is `package`.
fn row(package: &str) -> Option<&'static DraftModule> {
    DRAFTS.iter().find(|d| d.package == package)
}

/// Loads one draft BMM file by its path under [`ROOT`].
///
/// # Errors
/// Returns an error if the file cannot be read or parsed.
fn load_draft(file: &str) -> Result<BmmSchema, Box<dyn std::error::Error>> {
    let path = Path::new(ROOT).join(file);
    let src =
        std::fs::read_to_string(&path).map_err(|e| format!("draft BMM {}: {e}", path.display()))?;
    Ok(BmmSchema::parse_json(&src)?)
}

/// The schema id a loaded schema answers to in another schema's `includes`
/// (`openehr_rm_1.2.0`).
fn schema_id(schema: &BmmSchema) -> String {
    format!("openehr_{}_{}", schema.schema_name, schema.rm_release)
}

/// The included drafts of `draft` in [`DraftModule::draft_deps`] order, each
/// checked to share the draft's dependency generations so one model holds
/// both, and none of them reaching `draft` again.
///
/// # Errors
/// Returns an error if a package names no row, an included draft merges a
/// dependency generation `draft` does not, or the inclusions form a cycle.
fn included_drafts(
    draft: &'static DraftModule,
) -> Result<Vec<&'static DraftModule>, Box<dyn std::error::Error>> {
    let mut out = Vec::with_capacity(draft.draft_deps.len());
    for package in draft.draft_deps {
        let dep = row(package).ok_or_else(|| {
            format!(
                "draft {}: includes the draft package {package}, which no row emits",
                draft.file
            )
        })?;
        if let Some(extra) = dep.model_deps.iter().find(|g| {
            !draft
                .model_deps
                .iter()
                .any(|own| own.key == g.key && own.generation == g.generation)
        }) {
            return Err(format!(
                "draft {}: the included draft {} merges {} {}, which this draft does not",
                draft.file, dep.file, extra.key, extra.generation
            )
            .into());
        }
        let mut stack = vec![dep];
        let mut seen = BTreeSet::new();
        while let Some(next) = stack.pop() {
            if next.package == draft.package {
                return Err(
                    format!("draft {}: includes itself through {}", draft.file, dep.file).into(),
                );
            }
            if seen.insert(next.package) {
                stack.extend(next.draft_deps.iter().filter_map(|p| row(p)));
            }
        }
        out.push(dep);
    }
    Ok(out)
}

/// The full module path of every class an included draft emits, named from
/// the crate `crate_name` (`openehr_cds::draft::cds_3_0::module::module_id`).
///
/// # Errors
/// Returns an error if the included draft does not compose.
fn included_exports(
    dep: &'static DraftModule,
    crate_name: &str,
) -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let composed = compose_draft(dep)?;
    let krate = if dep.crate_name == crate_name {
        "crate".to_owned()
    } else {
        dep.crate_name.replace('-', "_")
    };
    Ok(emittable_specs(&composed.model, &composed.schema)
        .into_iter()
        .map(|s| {
            let path = format!(
                "{krate}::{}::{}",
                dep.module_path(),
                type_module_path(&composed.schema, &s)
            );
            (s, path)
        })
        .collect())
}

/// Resolves a draft row into its schema, model and reference index.
///
/// # Errors
/// Returns an error if the row targets no openEHR crate, a BMM file cannot be
/// loaded, the draft's `includes` differ from the declared ones or name a
/// schema neither the dependencies nor the included drafts load, an included
/// draft does not compose, a class refers to a type that resolves nowhere, or
/// a field is typed by a class of another crate that the draft widens.
pub(crate) fn compose_draft(
    draft: &'static DraftModule,
) -> Result<ComposedDraft, Box<dyn std::error::Error>> {
    check_target(draft)?;
    let schema = load_draft(draft.file)?;
    let declared: BTreeSet<&str> = draft.includes.iter().copied().collect();
    let found: BTreeSet<&str> = schema.includes.iter().map(String::as_str).collect();
    if declared != found {
        return Err(format!(
            "draft {}: includes {found:?}, the draft table declares {declared:?}",
            draft.file
        )
        .into());
    }
    let included = included_drafts(draft)?;
    let mut dep_schemas = generation_dep_schemas(draft.model_deps)?;
    // The classes of each schema merged before the draft, by the crate that emits them.
    let mut bound = BTreeSet::new();
    for dep in draft.model_deps {
        let schemas = generation_dep_schemas(std::slice::from_ref(dep))?;
        if lookup(dep.key)?.crate_name != draft.crate_name {
            bound.extend(schemas.iter().flat_map(|s| s.classes.keys().cloned()));
        }
    }
    for dep in &included {
        let own = load_draft(dep.file)?;
        if dep.crate_name != draft.crate_name {
            bound.extend(own.classes.keys().cloned());
        }
        dep_schemas.push(own);
    }
    let loaded: BTreeSet<String> = dep_schemas.iter().map(schema_id).collect();
    if let Some(missing) = declared.iter().find(|id| !loaded.contains(**id)) {
        return Err(format!(
            "draft {}: includes {missing}, which neither a dependency generation nor an \
             included draft loads",
            draft.file
        )
        .into());
    }
    let mut refs: Vec<&BmmSchema> = dep_schemas.iter().collect();
    refs.push(&schema);
    let model = Model::merged(&refs);
    let mut external = external_index(draft.prelude_deps, draft.crate_name)?;
    for dep in &included {
        external = external.with(included_exports(dep, draft.crate_name)?);
    }
    let unresolved = unresolved_types(&model, &schema, &external);
    if !unresolved.is_empty() {
        return Err(format!(
            "draft {}: types resolved nowhere (neither the draft nor its dependency \
             generations define them): {}",
            draft.file,
            unresolved.into_iter().collect::<Vec<_>>().join(", ")
        )
        .into());
    }
    let widened = widened_bound_fields(&model, &schema, &bound);
    if !widened.is_empty() {
        return Err(format!(
            "draft {}: fields typed by a class of another crate that the draft widens, whose \
             published type cannot hold the draft's subclasses: {}",
            draft.file,
            widened.into_iter().collect::<Vec<_>>().join(", ")
        )
        .into());
    }
    Ok(ComposedDraft {
        schema,
        model,
        dep_schemas,
        external,
        bound,
    })
}

/// Every `Class.attribute -> TYPE` a draft class refers to that neither the
/// draft nor a dependency generation defines.
fn unresolved_types(model: &Model, schema: &BmmSchema, external: &External) -> BTreeSet<String> {
    let local = emittable_specs(model, schema);
    let mut out = BTreeSet::new();
    for (name, class) in &schema.classes {
        for spec in model.referenced_specs(class, &[], &BTreeMap::default()) {
            if !local.contains(&spec) && !external.contains(&spec) {
                out.insert(format!("{name} -> {spec}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        DRAFT_REF_TARGETS, DRAFTS, DraftModule, MODULE, check_target, compose_draft,
        unresolved_types,
    };
    use crate::analyze::reemit::widened_bound_fields;
    use crate::load::bmm::{BmmPropKind, BmmSchema, BmmType};

    #[test]
    fn every_draft_composes_against_its_declared_includes() {
        for d in DRAFTS {
            let composed = compose_draft(d).unwrap_or_else(|e| panic!("{}: {e}", d.file));
            assert!(!composed.schema.classes.is_empty(), "{}", d.file);
        }
    }

    #[test]
    fn every_draft_targets_an_openehr_crate_with_a_draft_feature() {
        // The drift check, `.gitattributes` and the Sonar scope find the draft
        // modules under `crates/`, and the crate compiles them behind `draft`.
        for d in DRAFTS {
            assert_eq!(check_target(d), Ok(()), "{}", d.file);
            let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(d.crate_dir)
                .join("Cargo.toml");
            let text = std::fs::read_to_string(&manifest).expect("the crate manifest reads");
            let (_, after) = text
                .split_once("\n[features]\n")
                .unwrap_or_else(|| panic!("{}: no [features]", d.crate_dir));
            let features = after.split("\n[").next().unwrap_or_default();
            let declares = |name: &str| {
                features
                    .lines()
                    .find(|l| l.split('=').next().is_some_and(|k| k.trim() == name))
            };
            assert!(
                declares(MODULE).is_some(),
                "{}: no draft feature",
                d.crate_dir
            );
            assert!(
                declares("default").is_none_or(|l| !l.contains(&format!("\"{MODULE}\""))),
                "{}: draft is a default feature",
                d.crate_dir
            );
        }
    }

    #[test]
    fn a_row_that_targets_an_application_crate_is_refused() {
        for (crate_name, crate_dir) in [
            ("ferroehr", "app/ferroehr"),
            ("openehr-rm", "app/ferroehr"),
            ("openehr-rm", "crates/openehr-am"),
        ] {
            let row = DraftModule {
                crate_name,
                crate_dir,
                ..*DRAFTS.first().expect("a draft row")
            };
            assert!(check_target(&row).is_err(), "{crate_name} in {crate_dir}");
            assert!(
                compose_draft_owned(row).is_err(),
                "{crate_name} in {crate_dir}"
            );
        }
    }

    /// [`compose_draft`] over a row built in the test.
    fn compose_draft_owned(row: DraftModule) -> Result<(), String> {
        let row: &'static DraftModule = Box::leak(Box::new(row));
        compose_draft(row).map(|_| ()).map_err(|e| e.to_string())
    }

    #[test]
    fn a_type_no_schema_defines_is_refused() {
        let d = &DRAFTS[0];
        let composed = compose_draft(d).expect("the access log draft composes");
        let src = std::fs::read_to_string(std::path::Path::new(super::ROOT).join(d.file))
            .expect("the draft BMM reads");
        // ACCESS_CHANNEL.interface, the one property after its name typed DV_CODED_TEXT.
        let name = "\"name\": \"interface\"";
        let (head, tail) = src.split_once(name).expect("ACCESS_CHANNEL.interface");
        let tail = tail.replacen("\"DV_CODED_TEXT\"", "\"NO_SUCH_CLASS\"", 1);
        let edited = format!("{head}{name}{tail}");
        let broken = BmmSchema::parse_json(&edited).expect("the edited draft parses");
        let deps = crate::plan::composition::generation_dep_schemas(d.model_deps)
            .expect("the dependency generations load");
        let mut all: Vec<&BmmSchema> = deps.iter().collect();
        all.push(&broken);
        let model = crate::analyze::Model::merged(&all);
        let unresolved = unresolved_types(&model, &broken, &composed.external);
        assert_eq!(
            unresolved.into_iter().collect::<Vec<_>>(),
            vec!["ACCESS_CHANNEL -> NO_SUCH_CLASS".to_owned()]
        );
    }

    /// The row whose package is `package`.
    fn row(package: &str) -> &'static DraftModule {
        DRAFTS
            .iter()
            .find(|d| d.package == package)
            .unwrap_or_else(|| panic!("no {package} row"))
    }

    #[test]
    fn an_included_draft_resolves_from_the_crate_that_emits_it() {
        let proc = compose_draft(row("proc_2_0")).expect("the PROC draft composes");
        assert_eq!(
            proc.external.module_of("MODULE_ID"),
            Some("openehr_cds::draft::cds_3_0::module::module_id")
        );
        assert_eq!(
            proc.external.module_of("DATA_REQUIREMENT"),
            Some("openehr_cds::draft::cds_3_0::data::data_requirement")
        );
        // The included draft's classes are another crate's, so PROC binds them.
        for bound in ["MODULE_ID", "LOCATABLE", "OBJECT_ID", "AUTHORED_RESOURCE"] {
            assert!(proc.bound.contains(bound), "{bound}");
        }
        assert!(!proc.bound.contains("TASK_PLAN"));
        // Inside openehr-rm the RM is the crate's own, and only BASE is bound.
        let control =
            compose_draft(row("access_control")).expect("the access control draft composes");
        assert!(control.bound.contains("OBJECT_ID"));
        assert!(!control.bound.contains("LOCATABLE"));
    }

    #[test]
    fn an_included_draft_no_row_emits_or_that_includes_its_includer_is_refused() {
        let missing = DraftModule {
            draft_deps: &["no_such_package"],
            ..*row("proc_2_0")
        };
        let err = compose_draft_owned(missing).expect_err("an unknown package is refused");
        assert!(err.contains("no_such_package"), "{err}");
        // A CDS row that includes the PROC row, which includes the CDS row.
        let cycle = DraftModule {
            package: "cds_3_0",
            draft_deps: &["proc_2_0"],
            ..*row("cds_3_0")
        };
        let cycle: &'static DraftModule = Box::leak(Box::new(cycle));
        let err = super::included_drafts(cycle)
            .map(|_| ())
            .expect_err("a cycle is refused");
        assert!(err.to_string().contains("includes itself"), "{err}");
    }

    #[test]
    fn a_field_typed_by_a_class_of_another_crate_the_draft_widens_is_refused() {
        let composed = compose_draft(row("proc_2_0")).expect("the PROC draft composes");
        let mut broken = composed.schema.clone();
        let focus = broken
            .classes
            .get_mut("WORKLIST_ENTRY")
            .and_then(|c| c.properties.iter_mut().find(|p| p.name == "focus"))
            .expect("WORKLIST_ENTRY.focus");
        // `TASK_PLAN` and `PLAN_ITEM` widen RM `LOCATABLE`, which openehr-rm defines.
        focus.kind = BmmPropKind::Single(BmmType::Simple("LOCATABLE".to_owned()));
        let mut all: Vec<&BmmSchema> = composed.dep_schemas.iter().collect();
        all.push(&broken);
        let model = crate::analyze::Model::merged(&all);
        assert_eq!(
            widened_bound_fields(&model, &broken, &composed.bound)
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["WORKLIST_ENTRY -> LOCATABLE".to_owned()]
        );
        assert!(
            widened_bound_fields(&composed.model, &composed.schema, &composed.bound).is_empty()
        );
    }

    #[test]
    fn no_draft_ref_target_shadows_another_table() {
        for r in DRAFT_REF_TARGETS {
            assert!(
                crate::plan::overrides::ref_target(r.class, r.attr).is_none()
                    && crate::plan::authored_refs::authored_ref_target(r.class, r.attr).is_none(),
                "{}.{} is in the RM or authored table too",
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
