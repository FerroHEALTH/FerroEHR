// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `v2_4` (ADL2 / OPT2) → Web Template front end, over real ADL2 corpus
//! sources compiled to OPTs.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration-test assertions and fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]
#![expect(
    clippy::items_after_statements,
    reason = "fixture helper fns are declared next to the assertions that use them, which keeps each case self-contained"
)]

use std::path::Path;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::beom::core::expression::Expression;
use openehr_lang::v1_1::beom::core::operator_kind::OperatorKind;
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{
    DetailLevel, ExampleType, example_composition, example_root_instance,
};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::constraint::{SlotAssertion, SlotDefect};
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateCardinality, WebTemplateNode};
use openehr_sdt::rm_instance::{ValidationKind, validate_rm_and_terminology};

const OBS_UPGRADE: &str =
    "upgrade/upgrade_from_14/openEHR-EHR-OBSERVATION.upgrade_add_use_nodes.v1.0.0.adls";
const OBS_APGAR: &str = "features/terminology/term_bindings/openEHR-EHR-OBSERVATION.term_bindings_paths_use_refs.v1.0.0.adls";
const COMP_ANNOTATIONS: &str =
    "features/description/annotations/openEHR-EHR-COMPOSITION.annotations_rm_path.v1.0.0.adls";

fn corpus_dir() -> String {
    format!(
        "{}/../openehr-adl/tests/corpus/adl2-reference",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn read(rel: &str) -> String {
    let p = format!("{}/{rel}", corpus_dir());
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {p}: {e}"))
}

/// A repository over the whole `adl2-reference` tree so specialisation parents
/// and `use_archetype` fillers resolve during `create_opt`.
fn corpus_repo() -> ArchetypeRepository {
    let mut repo = ArchetypeRepository::default();
    fn walk(dir: &Path, repo: &mut ArchetypeRepository) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, repo);
            } else if p.extension().is_some_and(|x| x == "adls")
                && let Ok(src) = std::fs::read_to_string(&p)
                && let Ok(a) = parse_artefact(&src, Dialect::Adl2)
            {
                repo.insert(a);
            }
        }
    }
    walk(Path::new(&corpus_dir()), &mut repo);
    repo
}

/// Compile a corpus source to its WebTemplate through the `v2_4` front end.
fn web_template(rel: &str) -> WebTemplate {
    let archetype = parse_artefact(&read(rel), Dialect::Adl2).expect("parse ADL2");
    let opt = create_opt(&archetype, &corpus_repo()).expect("create_opt");
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("build v2_4 web template")
}

fn rm_types(node: &WebTemplateNode) -> Vec<String> {
    let mut out = vec![node.rm_type.clone()];
    for c in &node.children {
        out.extend(rm_types(c));
    }
    out
}

/// Every node (depth-first) whose RM type equals `rm_type`.
fn collect_typed<'a>(node: &'a WebTemplateNode, rm_type: &str, out: &mut Vec<&'a WebTemplateNode>) {
    if node.rm_type == rm_type {
        out.push(node);
    }
    for c in &node.children {
        collect_typed(c, rm_type, out);
    }
}

/// The first node (depth-first) whose json `id` equals `id`.
fn find<'a>(node: &'a WebTemplateNode, id: &str) -> Option<&'a WebTemplateNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|c| find(c, id))
}

fn unit_list(node: &WebTemplateNode) -> Vec<String> {
    node.inputs
        .iter()
        .filter(|i| i.suffix.as_deref() == Some("unit"))
        .flat_map(|i| i.list.iter().map(|c| c.value.clone()))
        .collect()
}

fn code_list(node: &WebTemplateNode) -> Vec<String> {
    node.inputs
        .iter()
        .filter(|i| i.suffix.as_deref() == Some("code"))
        .flat_map(|i| i.list.iter().map(|c| c.value.clone()))
        .collect()
}

// ── template identity + root shape ───────────────────────────────────────────

#[test]
fn carries_template_id_semver_and_interface_root_id() {
    let wt = web_template(COMP_ANNOTATIONS);
    assert_eq!(
        wt.template_id,
        "openEHR-EHR-COMPOSITION.annotations_rm_path.v1.0.0"
    );
    // OPT2 carries a semantic version (master07.05); the WT `version` is the
    // format version, `semVer` the template release version.
    assert_eq!(wt.sem_ver.as_deref(), Some("1.0.0"));
    assert_eq!(wt.version, "2.3");
    assert_eq!(wt.tree.rm_type, "COMPOSITION");
    // master04 §"Web Template Metadata": the root nodeId is the archetype id in
    // interface (major-version) form, not the internal concept code.
    assert_eq!(
        wt.tree.node_id.as_deref(),
        Some("openEHR-EHR-COMPOSITION.annotations_rm_path.v1")
    );
    assert_eq!(wt.tree.min, Some(1));
    assert_eq!(wt.tree.max, 1);
}

#[test]
fn synthesizes_the_composition_in_context_children() {
    // master04 §"Web Template Metadata": the RM-mandatory context children an OPT
    // leaves unconstrained are synthesized (shared with the OPT-1.4 front end).
    let wt = web_template(COMP_ANNOTATIONS);
    let ids: Vec<&str> = wt.tree.children.iter().map(|c| c.id.as_str()).collect();
    for expected in ["category", "language", "territory", "composer"] {
        assert!(
            ids.contains(&expected),
            "missing in-context child {expected}; got {ids:?}"
        );
    }
    let ctx = wt
        .tree
        .children
        .iter()
        .find(|c| c.rm_type == "EVENT_CONTEXT");
    assert!(ctx.is_some(), "the context wrapper is synthesized");
}

const ACTION_PARTICIPATIONS: &str = "features/reference_model/participations/openEHR-EHR-ACTION.procedure_participations.v1.0.0.adls";

/// The in-context child of `node` at `aql_path`, asserted `DV_DATE_TIME`, 1..1.
fn in_context_datetime<'a>(node: &'a WebTemplateNode, aql_path: &str) -> &'a WebTemplateNode {
    let child = node
        .children
        .iter()
        .find(|c| c.aql_path == aql_path)
        .unwrap_or_else(|| panic!("{} has no child at {aql_path}", node.aql_path));
    assert_eq!(child.rm_type, "DV_DATE_TIME", "{aql_path}");
    assert_eq!((child.min, child.max), (Some(1), 1), "{aql_path}");
    assert_eq!(child.in_context, Some(true), "{aql_path}");
    child
}

#[test]
fn synthesizes_action_time_and_history_origin() {
    // RM `ehr` §ACTION `time`, `data_structures` §HISTORY `origin`; ITS-REST
    // `simplified_formats` master05 §ACTION `/time`, §OBSERVATION `/history_origin`.
    let action = web_template(ACTION_PARTICIPATIONS);
    assert_eq!(in_context_datetime(&action.tree, "/time").id, "time");
    let observation = web_template(OBS_APGAR);
    let origin = in_context_datetime(&observation.tree, "/data[id3]/origin");
    assert_eq!(origin.id, "history_origin");
}

// ── generation + the validation bar (RM invariants + terminology) ────────────

#[test]
fn example_generation_validates_at_every_level() {
    // The validation bar for v2_4 examples: RM class invariants + RM-mandated
    // terminology, template-independent (module NOTE — no v2_4 structural
    // conformance walk). Every detail level must be clean.
    let wt = web_template(COMP_ANNOTATIONS);
    for level in [
        DetailLevel::Required,
        DetailLevel::Medium,
        DetailLevel::Complete,
    ] {
        let comp = example_composition(&wt, level).expect("the example builds");
        let msgs = validate_rm_and_terminology(&comp, "COMPOSITION");
        assert!(
            msgs.is_empty(),
            "example at {level:?} has RM/terminology violations: {msgs:?}"
        );
        assert_eq!(
            comp.get("_type").and_then(|v| v.as_str()),
            Some("COMPOSITION")
        );
    }
}

#[test]
fn example_generation_is_deterministic() {
    let wt = web_template(COMP_ANNOTATIONS);
    let a = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
    let b = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
    assert_eq!(a, b, "two calls produce identical JSON");
    // The output form populates a deterministic uid.
    let output = || {
        let mut example =
            openehr_sdt::flat::example::example_composition_tree(&wt, DetailLevel::Medium)
                .expect("the example builds");
        example
            .apply_output_uid(&wt.template_id)
            .expect("the uid applies");
        example.to_value()
    };
    assert_eq!(output(), output());
    assert_eq!(
        ExampleType::from_query(Some("output")),
        Ok(ExampleType::Output)
    );
}

// ── the v2_4 inputs mapping (C_ATTRIBUTE_TUPLE / C_TERMINOLOGY_CODE) ──────────

#[test]
fn quantity_units_come_from_the_magnitude_units_tuple() {
    // AOM2 `DV_QUANTITY` constrains `[magnitude, units]` as a co-varying tuple
    // (and a plain `magnitude`/`units` form); each unit surfaces as a coded
    // `unit` value.
    let wt = web_template(OBS_UPGRADE);
    let mut quantities: Vec<&WebTemplateNode> = Vec::new();
    collect_typed(&wt.tree, "DV_QUANTITY", &mut quantities);
    let all_units: Vec<String> = quantities.iter().flat_map(|n| unit_list(n)).collect();
    // The `[magnitude, units]` tuple form (blood_glucose: mmol/l, mg/dl) …
    assert!(
        all_units.contains(&"mmol/l".to_owned()) && all_units.contains(&"mg/dl".to_owned()),
        "expected the tuple units, got {all_units:?}"
    );
    // … and the plain `units` C_STRING form (dose: gm, U).
    assert!(
        all_units.contains(&"gm".to_owned()) && all_units.contains(&"U".to_owned()),
        "expected the plain-form units, got {all_units:?}"
    );
}

#[test]
fn coded_text_expands_at_codes_and_ac_code_value_sets() {
    let wt = web_template(OBS_UPGRADE);
    // A `defining_code` constrained to an explicit at-code list.
    let status = find(&wt.tree, "test_status").expect("test_status DV_CODED_TEXT");
    assert!(
        code_list(status).contains(&"at38".to_owned()),
        "at-code list: {:?}",
        code_list(status)
    );
    // A `defining_code` constrained to an ac-code resolves to its archetype-local
    // value-set members (AOM2 §C_TERMINOLOGY_CODE).
    let intake = find(&wt.tree, "intake").expect("intake DV_CODED_TEXT (ac-code)");
    let codes = code_list(intake);
    assert!(
        codes.iter().all(|c| c.starts_with("at")) && codes.len() >= 2,
        "value-set members: {codes:?}"
    );
    // Rubric labels are resolved (not bare codes) where the archetype defines them.
    let labelled = intake
        .inputs
        .iter()
        .flat_map(|i| &i.list)
        .any(|cv| cv.label.as_deref().is_some_and(|l| l != cv.value));
    assert!(labelled, "coded value labels resolve to archetype rubrics");
}

#[test]
fn ordinal_values_carry_ordinal_integers() {
    // AOM2 `DV_ORDINAL` constrains `[value, symbol]`; the integer value rides on
    // each coded option's `ordinal`.
    let wt = web_template(OBS_APGAR);
    let effort = find(&wt.tree, "respiratory_effort").expect("a DV_ORDINAL leaf");
    let ordinals: Vec<i32> = effort
        .inputs
        .iter()
        .flat_map(|i| &i.list)
        .filter_map(|cv| cv.ordinal)
        .collect();
    assert_eq!(ordinals, vec![0, 1, 2], "ordinal integers");
}

// ── level removal (master04 §"Level Removal") ────────────────────────────────

#[test]
fn history_and_item_structures_are_level_removed() {
    // The always-collapsed wrapper types carry no node in the compacted tree
    // (master04 §"Always Collapsed Wrapper Types").
    let wt = web_template(OBS_UPGRADE);
    let types = rm_types(&wt.tree);
    for collapsed in ["HISTORY", "ITEM_TREE", "ITEM_STRUCTURE"] {
        assert!(
            !types.contains(&collapsed.to_owned()),
            "{collapsed} should be level-removed, tree types: {types:?}"
        );
    }
    // An ELEMENT of one value is that value. The template says nothing of the
    // value of `ELEMENT[id79]`, so any is admitted (ADL2 master04.3 §"Any"
    // Constraints) and its node holds the alternatives (#8416).
    let mut elements = Vec::new();
    collect_typed(&wt.tree, "ELEMENT", &mut elements);
    let ids: Vec<_> = elements.iter().map(|e| e.node_id.as_deref()).collect();
    assert_eq!(ids, [Some("id79")], "tree types: {types:?}");
    assert!(
        elements.iter().all(|e| e.children.len() > 1),
        "an ELEMENT of one value should be level-removed"
    );
}

#[test]
fn single_event_collapses_but_multiple_events_are_retained() {
    // Conditional EVENT collapse (master04 §"Conditionally Collapsed Wrapper
    // Types"): a lone `max=1` event is collapsed; sibling events are retained.
    let single = web_template(OBS_UPGRADE);
    assert!(
        !rm_types(&single.tree).iter().any(|t| t.ends_with("EVENT")),
        "the lone Any-event is collapsed"
    );
    let multiple = web_template(OBS_APGAR);
    let point_events = rm_types(&multiple.tree)
        .iter()
        .filter(|t| t.as_str() == "POINT_EVENT")
        .count();
    assert!(
        point_events >= 2,
        "the apgar OBSERVATION retains its multiple POINT_EVENTs, got {point_events}"
    );
}

// ── node-id generation (master04 §"Node ID Generation Rules") ─────────────────

#[test]
fn sibling_ids_are_unique() {
    // The upgrade OBSERVATION has repeated node names (`added_by_post-parse_
    // processor`) that must get the sibling-uniqueness suffix.
    let wt = web_template(OBS_UPGRADE);
    assert!(
        all_sibling_ids_unique(&wt.tree),
        "sibling ids must be unique per parent"
    );
    // And the dedup actually fired somewhere in this template.
    let mut ids = Vec::new();
    collect_ids(&wt.tree, &mut ids);
    assert!(
        ids.iter().any(|i| i.ends_with("_1")),
        "the duplicate-name dedup suffix (_1) is present"
    );
}

fn all_sibling_ids_unique(node: &WebTemplateNode) -> bool {
    let mut seen = std::collections::HashSet::new();
    if !node.children.iter().all(|c| seen.insert(c.id.clone())) {
        return false;
    }
    node.children.iter().all(all_sibling_ids_unique)
}

fn collect_ids(node: &WebTemplateNode, out: &mut Vec<String>) {
    out.push(node.id.clone());
    for c in &node.children {
        collect_ids(c, out);
    }
}

// ── archetype-conformance validation (#269): the v2_4 builder now populates the
//    validation-only constraint fields the walk reads, symmetric with OPT 1.4 ──

/// Every `card_all` entry in the tree (depth-first).
fn collect_card_all<'a>(node: &'a WebTemplateNode, out: &mut Vec<&'a WebTemplateCardinality>) {
    out.extend(node.card_all.iter());
    for c in &node.children {
        collect_card_all(c, out);
    }
}

/// Pad every `items` container currently holding 1..=6 members up to 8 by cloning
/// its first member — exceeding an AOM2 `items cardinality {1..6}` upper bound.
fn pad_items(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Array(a) => {
            for item in a.iter_mut() {
                pad_items(item);
            }
        }
        serde_json::Value::Object(o) => {
            let keys: Vec<String> = o.keys().cloned().collect();
            for k in keys {
                if let Some(val) = o.get_mut(&k) {
                    pad_items(val);
                }
            }
            if let Some(serde_json::Value::Array(items)) = o.get_mut("items")
                && items.len() <= 6
                && let Some(proto) = items.first().cloned()
            {
                while items.len() < 8 {
                    items.push(proto.clone());
                }
            }
        }
        _ => {}
    }
}

#[test]
fn v2_4_populates_archetype_conformance_constraints() {
    // The v2_4 front end captures every constraining cardinality (AOM2
    // §C_ATTRIBUTE).
    let wt = web_template(OBS_APGAR);
    let mut cards = Vec::new();
    collect_card_all(&wt.tree, &mut cards);
    assert!(
        cards.iter().any(|c| c.max == 6),
        "the `items {{1..6}}` bounded cardinality is captured, got {:?}",
        cards.iter().map(|c| (c.min, c.max)).collect::<Vec<_>>()
    );
    assert!(
        cards.iter().any(|c| c.min == Some(1) && c.max == -1),
        "the `events {{1..*}}` cardinality is captured, got {:?}",
        cards.iter().map(|c| (c.min, c.max)).collect::<Vec<_>>()
    );
}

#[test]
fn v2_4_archetype_conformance_walk_enforces_cardinality() {
    let wt = web_template(OBS_APGAR);
    // A self-consistent example has no cardinality violation; an OBSERVATION root
    // has no example COMPOSITION, so the instance is the root class's own.
    let comp = example_root_instance(&wt, DetailLevel::Complete).expect("the example builds");
    let baseline = validate_archetype_conformance(&comp, &wt);
    assert!(
        !baseline
            .iter()
            .any(|m| m.kind == ValidationKind::Cardinality),
        "baseline example must have no cardinality violation, got {baseline:?}"
    );
    // Padding a constrained `items` container beyond its `{1..6}` upper bound is
    // rejected with the SAME typed outcome the OPT-1.4 path produces
    // (`ValidationKind::Cardinality`).
    let mut bad = comp;
    pad_items(&mut bad);
    let msgs = validate_archetype_conformance(&bad, &wt);
    assert!(
        msgs.iter().any(|m| m.kind == ValidationKind::Cardinality),
        "expected a Cardinality violation after exceeding `items {{1..6}}`, got {:?}",
        msgs.iter()
            .map(|m| (m.kind, m.path.clone()))
            .collect::<Vec<_>>()
    );
}

/// A template filling a slot with a separate archetype projects the filler's
/// subtree (OPT2 master03: the OPT inlines every filler).
const FILLER_ARCHETYPE: &str = r#"archetype (adl_version=2.0.6; rm_release=1.0.2; generated)
    openEHR-EHR-OBSERVATION.cnf_count_a.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">
    original_author = <
        ["name"] = <"openEHR CNF">
    >

definition
    OBSERVATION[id1] matches {    -- Observation one
        data matches {
            HISTORY[id2] matches {
                events cardinality matches {1..*; unordered} matches {
                    POINT_EVENT[id3] occurrences matches {0..*} matches {
                        data matches {
                            ITEM_TREE[id4] matches {
                                items cardinality matches {1..1; unordered} matches {
                                    ELEMENT[id5] occurrences matches {1..1} matches {
                                        value matches {
                                            DV_COUNT[id6]
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <text = <"Observation one">; description = <"A constrained observation">>
            ["id2"] = <text = <"History">; description = <"Event history">>
            ["id3"] = <text = <"Any event">; description = <"A point event">>
            ["id4"] = <text = <"Tree">; description = <"Item tree">>
            ["id5"] = <text = <"Count item">; description = <"A count element">>
            ["id6"] = <text = <"Count value">; description = <"The count value">>
        >
    >
"#;

/// The CNF template that fills the content slot of [`FILLER_PARENT`].
const FILLER_TEMPLATE: &str =
    include_str!("../../../../corpus/fixtures/adl2/opt/flat_parity_a.adls");

/// The COMPOSITION archetype every CNF template specialises (AOM2 `TEMPLATE`
/// `Inv_is_specialised`).
const FILLER_PARENT: &str =
    include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");

#[test]
fn v2_4_template_filler_subtree_reaches_the_web_template() {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse_artefact(FILLER_ARCHETYPE, Dialect::Adl2).expect("parse filler archetype"));
    repo.insert(parse_artefact(FILLER_PARENT, Dialect::Adl2).expect("parse the template's parent"));
    let template = parse_artefact(FILLER_TEMPLATE, Dialect::Adl2).expect("parse template");
    let opt = create_opt(&template, &repo).expect("create_opt inlines the filler");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("build v2_4 web template");

    let mut observations = Vec::new();
    collect_typed(&wt.tree, "OBSERVATION", &mut observations);
    assert!(
        !observations.is_empty(),
        "the filled OBSERVATION must appear in the projected WebTemplate; tree rm types: {:?}",
        rm_types(&wt.tree)
    );
    let count = find(&wt.tree, "count_item").unwrap_or_else(|| {
        panic!(
            "count_item leaf missing; tree rm types: {:?}",
            rm_types(&wt.tree)
        )
    });
    // The shared shape pass compacts an ELEMENT to its value type (the Better
    // WebTemplate convention, identical to the OPT 1.4 front end).
    assert_eq!(count.rm_type, "DV_COUNT");
    // The generated Complete example must realize the mandatory leaf, and it
    // must satisfy its own template (the FLAT commit path depends on both).
    let comp = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
    assert!(
        comp.pointer("/content/0/archetype_details").is_some(),
        "the filled ENTRY must be an archetype root (RM composition entry.adoc §Invariants Is_archetype_root)"
    );
    let msgs = validate_archetype_conformance(&comp, &wt);
    assert!(
        msgs.is_empty(),
        "the Complete example must satisfy its own template, got {msgs:?}"
    );
}

/// The slot-assertion probe reads the assertion's expression tree
/// (`LANG/docs/BEL/master04-expression_object_model.adoc`); the fixture's three
/// includes have one `matches {/` spelling between them, and one literal id.
const SLOT_ARCHETYPE: &str = r#"archetype (adl_version=2.0.6; rm_release=1.0.2; generated)
    openEHR-EHR-COMPOSITION.wt_slot_probe.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">

definition
    COMPOSITION[id1] matches {    -- Slot probe
        content cardinality matches {0..*; unordered} matches {
            allow_archetype OBSERVATION[id2] occurrences matches {0..*} ∈ {
                include
                    archetype_id/value ∈ {/openEHR-EHR-OBSERVATION\.alpha\.v1/}
                    archetype_id/value    matches    {/openEHR-EHR-OBSERVATION\.beta\.v1/}
                    archetype_id/value matches {"openEHR-EHR-OBSERVATION.gamma.v1"}
            }
        }
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <text = <"Slot probe">; description = <"A composition with a slot">>
            ["id2"] = <text = <"Slot">; description = <"The probed slot">>
        >
    >
"#;

#[test]
fn v2_4_slot_patterns_come_from_the_assertion_tree() {
    let archetype = parse_artefact(SLOT_ARCHETYPE, Dialect::Adl2).expect("parse ADL2");
    let mut opt = create_opt(&archetype, &ArchetypeRepository::default()).expect("create_opt");
    // Strip every `string_expression`: the attribute is optional in the model
    // and only a serialisation of the tree, so a probe reading the tree is
    // unaffected while a string scan goes blind.
    strip_string_expressions(&mut opt.template.definition);
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("build v2_4 web template");

    let includes: Vec<SlotAssertion> = wt
        .tree
        .closed_attributes
        .iter()
        .flat_map(|a| a.slots.iter())
        .flat_map(|s| s.includes.iter().cloned())
        .collect();
    assert_eq!(
        includes,
        [
            SlotAssertion::Pattern(r"openEHR-EHR-OBSERVATION\.alpha\.v1".to_owned()),
            SlotAssertion::Pattern(r"openEHR-EHR-OBSERVATION\.beta\.v1".to_owned()),
            SlotAssertion::Ids(vec!["openEHR-EHR-OBSERVATION.gamma.v1".to_owned()]),
        ],
        "both regex includes are read from the tree, whatever their source spelling; \
         the literal-value include is an exact id, never invented into a regex"
    );
}

/// Two slots under `content`: one includes a literal id, one excludes one
/// (`AOM2/master04.5` §`C_STRING`: a `constraint` entry is a literal string or
/// a delimited regex), each beside the open opposite list that makes it
/// binding (`ADL2/master04.3` §Formal Semantics of include and exclude
/// Constraints).
const LITERAL_SLOT_ARCHETYPE: &str = r#"archetype (adl_version=2.0.6; rm_release=1.0.2; generated)
    openEHR-EHR-COMPOSITION.wt_literal_slot_probe.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">

definition
    COMPOSITION[id1] matches {    -- Literal slot probe
        content cardinality matches {0..*; unordered} matches {
            allow_archetype OBSERVATION[id2] occurrences matches {0..*} ∈ {
                include
                    archetype_id/value matches {"openEHR-EHR-OBSERVATION.gamma.v1"}
                exclude
                    archetype_id/value matches {/.*/}
            }
            allow_archetype OBSERVATION[id3] occurrences matches {0..*} ∈ {
                include
                    archetype_id/value matches {/.*/}
                exclude
                    archetype_id/value matches {"openEHR-EHR-OBSERVATION.delta.v1"}
            }
        }
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <text = <"Literal slot probe">; description = <"A composition with slots">>
            ["id2"] = <text = <"Include">; description = <"The literal include">>
            ["id3"] = <text = <"Exclude">; description = <"The literal exclude">>
        >
    >
"#;

const GAMMA: &str = "openEHR-EHR-OBSERVATION.gamma.v1";
const DELTA: &str = "openEHR-EHR-OBSERVATION.delta.v1";

fn literal_slot_opt() -> openehr_adl::opt::RawOpt {
    let archetype = parse_artefact(LITERAL_SLOT_ARCHETYPE, Dialect::Adl2).expect("parse ADL2");
    create_opt(&archetype, &ArchetypeRepository::default()).expect("create_opt")
}

#[test]
fn v2_4_literal_id_slot_assertions_match_exactly() {
    let opt = literal_slot_opt();
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("build v2_4 web template");
    let slots: Vec<_> = wt
        .tree
        .closed_attributes
        .iter()
        .flat_map(|a| a.slots.iter())
        .collect();
    let gamma = SlotAssertion::Ids(vec![GAMMA.to_owned()]);
    let delta = SlotAssertion::Ids(vec![DELTA.to_owned()]);
    let include = slots
        .iter()
        .find(|slot| slot.includes == [gamma.clone()])
        .expect("the literal include is kept");
    assert!(include.admits("OBSERVATION", GAMMA));
    assert!(!include.admits("OBSERVATION", "openEHR-EHR-OBSERVATION.gamma.v10"));
    assert!(!include.admits("OBSERVATION", DELTA));
    let exclude = slots
        .iter()
        .find(|slot| slot.excludes == [delta.clone()])
        .expect("the literal exclude is kept");
    assert!(!exclude.admits("OBSERVATION", DELTA));
}

#[test]
fn v2_4_a_slot_assertion_of_another_form_fails_closed() {
    let mut opt = literal_slot_opt();
    rewrite_slot_operators(&mut opt.template.definition);
    let refused = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect_err("an assertion that is no `matches` refuses the template");
    let FlatError::UnevaluableSlot { defect, .. } = refused else {
        panic!("the refusal is an unevaluable slot, got {refused:?}");
    };
    assert!(
        matches!(defect, SlotDefect::UnsupportedAssertion(_)),
        "got {defect:?}"
    );
}

/// Turn every slot assertion's `matches` into `=`, a form no slot evaluates.
fn rewrite_slot_operators(cco: &mut CComplexObject) {
    let attributes = match cco {
        CComplexObject::CComplexObject(d) => d.attributes.as_mut(),
        CComplexObject::CArchetypeRoot(r) => r.attributes.as_mut(),
    };
    for attr in attributes.into_iter().flatten() {
        for child in attr.children.iter_mut().flatten() {
            if let CObject::ArchetypeSlot(slot) = child {
                for a in slot
                    .includes
                    .iter_mut()
                    .flatten()
                    .chain(slot.excludes.iter_mut().flatten())
                {
                    if let Expression::ExprBinaryOperator(op) = a.expression.as_mut() {
                        op.operator = OperatorKind::Eq;
                    }
                }
            }
        }
    }
}

/// Clear `ASSERTION.string_expression` on every `ARCHETYPE_SLOT` in the tree.
fn strip_string_expressions(cco: &mut CComplexObject) {
    let attributes = match cco {
        CComplexObject::CComplexObject(d) => d.attributes.as_mut(),
        CComplexObject::CArchetypeRoot(r) => r.attributes.as_mut(),
    };
    for attr in attributes.into_iter().flatten() {
        for child in attr.children.iter_mut().flatten() {
            match child {
                CObject::ArchetypeSlot(slot) => {
                    for a in slot
                        .includes
                        .iter_mut()
                        .flatten()
                        .chain(slot.excludes.iter_mut().flatten())
                    {
                        a.string_expression = None;
                    }
                }
                CObject::CComplexObject(inner) => strip_string_expressions(inner),
                _ => {}
            }
        }
    }
}

#[test]
fn an_assumed_at_code_of_the_value_set_becomes_the_default_value() {
    // `defining_code matches {[ac1; at1002]}`: the assumed at-code is a member
    // of ac1's value set (AM `UML/classes/org.openehr.am.aom2.c_terminology_code.adoc`),
    // so the coded input offers it as `defaultValue`.
    let wt = web_template(
        "features/terminology/value_sets/openEHR-EHR-OBSERVATION.internal_value_set.v1.0.0.adls",
    );
    let position = find(&wt.tree, "position").expect("position DV_CODED_TEXT");
    let defaults: Vec<Option<&str>> = position
        .inputs
        .iter()
        .map(|input| input.default_value.as_ref().and_then(|v| v.as_str()))
        .collect();
    assert_eq!(defaults, vec![Some("at1002")], "{:?}", position.inputs);
    // An ac-code without an assumed value offers none.
    let cuff = find(&wt.tree, "cuff_size").expect("cuff_size DV_CODED_TEXT");
    assert!(
        cuff.inputs
            .iter()
            .all(|input| input.default_value.is_none())
    );
}

/// A base SECTION with one element, the parent of the overlay below.
const OVERLAY_SECTION: &str = "\
archetype (adl_version=2.4.0; rm_release=1.0.3)
    openEHR-EHR-SECTION.event_info.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"openEHR\">
    >

definition
    SECTION[at0000] matches {
        items matches {
            ENTRY[at0001] occurrences matches {0..*}
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000\"] = <
                text = <\"Event info\">
                description = <\"Event info\">
            >
            [\"at0001\"] = <
                text = <\"Entry\">
                description = <\"Entry\">
            >
        >
    >
";

/// A COMPOSITION with an open content slot.
const OVERLAY_COMPOSITION: &str = "\
archetype (adl_version=2.4.0; rm_release=1.0.3)
    openEHR-EHR-COMPOSITION.discharge.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"openEHR\">
    >

definition
    COMPOSITION[at0000] matches {
        content matches {
            allow_archetype SECTION[at0002] occurrences matches {0..*} matches {
                include
                    archetype_id/value matches {/.*/}
            }
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000\"] = <
                text = <\"Discharge\">
                description = <\"Discharge\">
            >
            [\"at0002\"] = <
                text = <\"Content\">
                description = <\"Content\">
            >
        >
    >
";

/// A template filling the slot with a local overlay of the SECTION.
const OVERLAY_TEMPLATE: &str = "\
template (adl_version=2.4.0; rm_release=1.0.3)
    openEHR-EHR-COMPOSITION.t_discharge.v1.0.0

specialize
    openEHR-EHR-COMPOSITION.discharge.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"openEHR\">
    >

definition
    COMPOSITION[at0000.1] matches {
        content matches {
            use_archetype SECTION[at0002.1, openEHR-EHR-SECTION.t_event_info.v1] occurrences matches {1}
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Templated discharge\">
                description = <\"Templated discharge\">
            >
        >
    >
----------------------------------------------------------------
template_overlay
    openEHR-EHR-SECTION.t_event_info.v1.0.0

specialize
    openEHR-EHR-SECTION.event_info.v1

definition
    SECTION[at0000.1] matches {
        items matches {
            ENTRY[at0001] occurrences matches {0..1}
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Templated event info\">
                description = <\"Templated event info\">
            >
        >
    >
";

/// A node under a template overlay carries its parent's published archetype id
/// (no specification governs the data id: our own design).
#[test]
fn a_node_under_a_template_overlay_carries_the_parent_archetype_id() {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse_artefact(OVERLAY_SECTION, Dialect::Adl2).expect("the section parses"));
    repo.insert(
        parse_artefact(OVERLAY_COMPOSITION, Dialect::Adl2).expect("the composition parses"),
    );
    let template = parse_artefact(OVERLAY_TEMPLATE, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds");
    let mut sections = Vec::new();
    collect_typed(&wt.tree, "SECTION", &mut sections);
    let [section] = sections.as_slice() else {
        panic!("one SECTION node, got {}", sections.len());
    };
    assert_eq!(
        section.node_id.as_deref(),
        Some("openEHR-EHR-SECTION.event_info.v1"),
        "the node takes the overlay's parent id"
    );
    assert!(
        section
            .aql_path
            .contains("[openEHR-EHR-SECTION.event_info.v1]")
            && !section.aql_path.contains("t_event_info"),
        "the path names the published archetype: {}",
        section.aql_path
    );
}

/// The key the builder reads is the key `openehr-adl` writes.
#[test]
fn the_overlay_parents_key_is_the_generators() {
    assert_eq!(
        openehr_sdt::flat::webtemplate::builder_v2_4::OVERLAY_PARENTS_KEY,
        openehr_adl::opt::OVERLAY_PARENTS_KEY
    );
}

/// A synthetic ADL 1.4 COMPOSITION whose `category` names an `openehr` code
/// and whose one context element is a local coded text with an assumed code.
const ADL14_CODED_COMPOSITION: &str = "\
archetype (adl_version=1.4)
\topenEHR-EHR-COMPOSITION.ferro_coded.v1

concept
\t[at0000]

language
\toriginal_language = <[ISO_639-1::en]>

description
\toriginal_author = <
\t\t[\"name\"] = <\"FerroEHR\">
\t>
\tlifecycle_state = <\"AuthorDraft\">
\tdetails = <
\t\t[\"en\"] = <
\t\t\tlanguage = <[ISO_639-1::en]>
\t\t\tpurpose = <\"A synthetic coded composition.\">
\t\t>
\t>

definition
\tCOMPOSITION[at0000] matches {
\t\tcategory matches {
\t\t\tDV_CODED_TEXT matches {
\t\t\t\tdefining_code matches {[openehr::433]}
\t\t\t}
\t\t}
\t\tcontext matches {
\t\t\tEVENT_CONTEXT matches {
\t\t\t\tother_context matches {
\t\t\t\t\tITEM_TREE[at0001] matches {
\t\t\t\t\t\titems cardinality matches {0..*; unordered} matches {
\t\t\t\t\t\t\tELEMENT[at0005] occurrences matches {0..1} matches {
\t\t\t\t\t\t\t\tvalue matches {
\t\t\t\t\t\t\t\t\t0|[local::at0006],
\t\t\t\t\t\t\t\t\t1|[local::at0007]
\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t}
\t\t\t\t\t\t\tELEMENT[at0002] occurrences matches {0..1} matches {
\t\t\t\t\t\t\t\tvalue matches {
\t\t\t\t\t\t\t\t\tDV_CODED_TEXT matches {
\t\t\t\t\t\t\t\t\t\tdefining_code matches {
\t\t\t\t\t\t\t\t\t\t\t[local::
\t\t\t\t\t\t\t\t\t\t\tat0003,
\t\t\t\t\t\t\t\t\t\t\tat0004;
\t\t\t\t\t\t\t\t\t\t\tat0003]
\t\t\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t\t}
\t\t\t\t\t\t\t}
\t\t\t\t\t\t}
\t\t\t\t\t}
\t\t\t\t}
\t\t\t}
\t\t}
\t}

ontology
\tterm_definitions = <
\t\t[\"en\"] = <
\t\t\titems = <
\t\t\t\t[\"at0000\"] = <text = <\"Coded\">; description = <\"Coded\">>
\t\t\t\t[\"at0001\"] = <text = <\"Tree\">; description = <\"Tree\">>
\t\t\t\t[\"at0002\"] = <text = <\"Priority\">; description = <\"Priority\">>
\t\t\t\t[\"at0003\"] = <text = <\"Routine\">; description = <\"Routine\">>
\t\t\t\t[\"at0004\"] = <text = <\"Urgent\">; description = <\"Urgent\">>
\t\t\t\t[\"at0005\"] = <text = <\"Severity\">; description = <\"Severity\">>
\t\t\t\t[\"at0006\"] = <text = <\"Mild\">; description = <\"Mild\">>
\t\t\t\t[\"at0007\"] = <text = <\"Severe\">; description = <\"Severe\">>
\t\t\t>
\t\t>
\t>
";

/// An at-coded ADL 2 template over [`ADL14_CODED_COMPOSITION`].
const ADL14_CODED_TEMPLATE: &str = "\
template (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.ferro_coded_template.v1.0.0

specialize
    openEHR-EHR-COMPOSITION.ferro_coded.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >
    details = <
        [\"en\"] = <
            language = <[ISO_639-1::en]>
            purpose = <\"A synthetic template.\">
        >
    >

definition
    COMPOSITION[at0000.1] matches {
        context matches {
            EVENT_CONTEXT matches {
                other_context matches {
                    ITEM_TREE[at0001] matches {
                        items matches {
                            ELEMENT[at0002] occurrences matches {1}
                        }
                    }
                }
            }
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <text = <\"Coded template\">; description = <\"Coded template\">>
        >
    >
";

/// An ADL 1.4 qualified term constraint reads as the 1.4 builder reads a
/// `C_CODE_PHRASE`.
#[test]
fn an_adl14_qualified_term_constraint_reads_as_its_codes() {
    let mut repo = ArchetypeRepository::default();
    repo.insert(
        parse_artefact(ADL14_CODED_COMPOSITION, Dialect::Adl14).expect("the archetype parses"),
    );
    let template =
        parse_artefact(ADL14_CODED_TEMPLATE, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds");

    let category = find(&wt.tree, "category").expect("a category node");
    let input = category.inputs.first().expect("a code input");
    assert_eq!(input.terminology.as_deref(), Some("openehr"));
    let codes: Vec<(&str, Option<&str>)> = input
        .list
        .iter()
        .map(|cv| (cv.value.as_str(), cv.label.as_deref()))
        .collect();
    assert_eq!(codes, [("433", Some("event"))]);

    let priority = find(&wt.tree, "priority").expect("a priority node");
    let input = priority.inputs.first().expect("a code input");
    assert_eq!(input.terminology, None);
    let codes: Vec<(&str, Option<&str>)> = input
        .list
        .iter()
        .map(|cv| (cv.value.as_str(), cv.label.as_deref()))
        .collect();
    assert_eq!(
        codes,
        [("at0003", Some("Routine")), ("at0004", Some("Urgent"))]
    );
    assert_eq!(input.default_value, Some(serde_json::json!("at0003")));
}

/// An ordinal of an archetype read in the ADL 1.4 dialect keeps each symbol's
/// `local::atNNNN` spelling, and the ADL 2 builder reads it as the at-code it
/// names, with the ordinal value beside it.
#[test]
fn an_adl14_ordinal_reads_as_its_symbols() {
    let mut repo = ArchetypeRepository::default();
    repo.insert(
        parse_artefact(ADL14_CODED_COMPOSITION, Dialect::Adl14).expect("the archetype parses"),
    );
    let template =
        parse_artefact(ADL14_CODED_TEMPLATE, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds");
    let severity = find(&wt.tree, "severity").expect("a severity node");
    let input = severity.inputs.first().expect("an ordinal input");
    let symbols: Vec<(&str, Option<&str>, Option<i32>)> = input
        .list
        .iter()
        .map(|cv| (cv.value.as_str(), cv.label.as_deref(), cv.ordinal))
        .collect();
    assert_eq!(
        symbols,
        [
            ("at0006", Some("Mild"), Some(0)),
            ("at0007", Some("Severe"), Some(1))
        ]
    );
}
