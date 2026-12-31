// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Specialisation flattening: overlay a differential child onto its flat parent.
//!
//! `AOM2/master08-validation.adoc` §Flattening and `ADL2/master09.02` to
//! `master09.10`; master08 defers the algorithm to the reference compiler, so the
//! ordering of the overlay concerns is our own design. [`flat_form`] flattens a
//! lineage top-down.
//!
//! A deleted node stays in the flat form stripped of its sub-structure, and only
//! the operational template removes it (`AOM2/master08-validation.adoc`
//! §Flattening; `ADL2/master09.04-spec_attrib_redef.adoc`).
//!
//! NOTE: keeping un-overridden proxies and open slots in the flat form is our
//! own design (no openEHR spec governs it), for a lossless flat form.

use std::collections::{BTreeMap, BTreeSet};

use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_attribute_tuple::CAttributeTuple;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::{
    CComplexObject, CComplexObjectData,
};
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::constraint_model::sibling_order::SiblingOrder;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_base::language::in_language;
use openehr_base::prelude::MultiplicityInterval;
use openehr_lang::nesting::{MAX_NESTING_DEPTH, Nesting};

use crate::adl14::authored_flat::flattening_parent;
use crate::aom::access::{
    child_occurrences, complex_attributes, complex_node_id, object_node_id, set_occurrences,
    sibling_order, strip_sibling_order,
};
use crate::aom::nesting::check_definition_nesting;
use crate::artefact::{ArchetypeRepository, view};
use crate::copies::{Copies, TooManyCopies};
use crate::validate::conformance::tuple_member_names;

mod navigate;

use navigate::{resolve_data_mut, resolve_object_mut};
use openehr_am::v2_4::aom2::definitions::adl_code_definitions::AdlCodeDefinitionsData;

/// A failure while flattening a specialised archetype against its parent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FlattenError {
    /// The archetype's declared specialisation parent is not in the repository.
    #[error("specialisation parent {0:?} was not found in the repository")]
    ParentNotFound(String),
    /// The specialisation lineage contains a cycle.
    #[error("specialisation lineage of {0:?} is cyclic")]
    CyclicLineage(String),
    /// A differential path in the child does not resolve in the flat parent.
    #[error("differential path {0:?} does not resolve in the flat parent")]
    UnresolvedDifferentialPath(String),
    /// The specialisation lineage is longer than the engine bound
    /// ([`openehr_lang::nesting::MAX_NESTING_DEPTH`] parents) — an
    /// implementation limit, not a spec rule.
    #[error("specialisation lineage exceeds the limit of {limit} levels")]
    LineageTooDeep {
        /// The bound that was crossed.
        limit: usize,
    },
    /// The flat form composes objects deeper than the engine bound
    /// ([`openehr_lang::nesting::MAX_NESTING_DEPTH`]): each artefact parses
    /// within it, but the differential paths place nodes below the parent's
    /// own depth — an implementation limit, not a spec rule.
    #[error("the flat form nests deeper than the limit of {limit} levels")]
    NestingTooDeep {
        /// The bound that was crossed.
        limit: usize,
    },
    /// The flat form copies more than one result may.
    #[error("the flat form is too large")]
    TooManyCopies(#[from] TooManyCopies),
}

/// Flatten `child` against its already-flattened parent `flat_parent` (for a
/// specialised parent, from [`flat_form`]); `repo` supplies proxy targets and
/// suppliers.
///
/// # Errors
/// [`FlattenError::UnresolvedDifferentialPath`] if a child differential path
/// cannot be located in the flat parent structure;
/// [`FlattenError::NestingTooDeep`] if the composed flat definition nests
/// past the engine bound, [`FlattenError::TooManyCopies`] if it copies more than `repo`
/// allows.
pub fn flatten(
    child: &Archetype,
    flat_parent: &Archetype,
    repo: &ArchetypeRepository,
) -> Result<Archetype, FlattenError> {
    flatten_within(child, flat_parent, &mut repo.copies())
}

/// [`flatten`] with what `copies` has left.
fn flatten_within(
    child: &Archetype,
    flat_parent: &Archetype,
    copies: &mut Copies,
) -> Result<Archetype, FlattenError> {
    let cv = view(child);
    let pv = view(flat_parent);
    let child_level = cv.specialisation_level();

    // Definition: start from a clone of the flat parent, restamp the root node
    // id to the child's specialised root, then overlay the child differential.
    let mut flat_def = pv.definition.clone();
    set_complex_node_id(&mut flat_def, complex_node_id(cv.definition).to_owned());
    overlay_root(&mut flat_def, cv.definition, child_level, copies)?;
    check_definition_nesting(&flat_def, Nesting::ROOT)
        .map_err(|e| FlattenError::NestingTooDeep { limit: e.limit })?;

    // Terminology (master09.09 term_definitions accumulate / value_sets replace;
    // master09.10 bindings override).
    let flat_term = merge_terminology(pv.terminology, cv.terminology);

    Ok(rebuild_flat(child, flat_def, flat_term))
}

/// The flat form of `archetype`, flattening its lineage top-down.
///
/// `master08` §Flattening: "process each parent in order from the top";
/// memoised per call. A non-specialised or ADL 1.4 archetype is its own flat
/// form.
///
/// # Errors
/// [`FlattenError::ParentNotFound`] if a lineage parent is absent from `repo`,
/// [`FlattenError::CyclicLineage`] on a lineage cycle,
/// [`FlattenError::LineageTooDeep`] past the engine bound on lineage length,
/// or a differential-path, nesting or copy error from [`flatten`].
pub fn flat_form(
    archetype: &Archetype,
    repo: &ArchetypeRepository,
) -> Result<Archetype, FlattenError> {
    flat_form_within(archetype, repo, &mut repo.copies())
}

/// [`flat_form`] with what `copies` has left.
pub(crate) fn flat_form_within(
    archetype: &Archetype,
    repo: &ArchetypeRepository,
    copies: &mut Copies,
) -> Result<Archetype, FlattenError> {
    flat_form_above(archetype, repo, &mut Vec::new(), copies)
}

/// [`flat_form_within`] for an ancestor of the `stack` of references met below it.
fn flat_form_above(
    archetype: &Archetype,
    repo: &ArchetypeRepository,
    stack: &mut Vec<String>,
    copies: &mut Copies,
) -> Result<Archetype, FlattenError> {
    let v = view(archetype);
    let Some(parent_id) = flattening_parent(&v) else {
        // Level-0 or ADL 1.4: the authored form, stamped not differential.
        return Ok(mark_flat(archetype));
    };
    let namespace = v.archetype_id.namespace.as_deref();
    let key = format!("{}::{parent_id}", namespace.unwrap_or_default());
    if stack.contains(&key) {
        return Err(FlattenError::CyclicLineage(parent_id.to_owned()));
    }
    if stack.len() >= MAX_NESTING_DEPTH {
        return Err(FlattenError::LineageTooDeep {
            limit: MAX_NESTING_DEPTH,
        });
    }
    let Some(parent) = repo.resolve(parent_id, namespace) else {
        return Err(FlattenError::ParentNotFound(parent_id.to_owned()));
    };
    stack.push(key);
    let flat_parent = flat_form_above(parent, repo, stack, copies)?;
    stack.pop();
    flatten_within(archetype, &flat_parent, copies)
}

// ── overlay ───────────────────────────────────────────────────────────────

/// Overlay the child root's attributes onto the flat definition root, honouring
/// differential paths (`master09.02` §Specialisation Paths).
fn overlay_root(
    flat_def: &mut CComplexObject,
    child_def: &CComplexObject,
    level: usize,
    copies: &mut Copies,
) -> Result<(), FlattenError> {
    // Root occurrences / rm-type overrides (rare, but valid).
    if let (CComplexObject::CComplexObject(fd), CComplexObject::CComplexObject(cd)) =
        (&mut *flat_def, child_def)
        && cd.occurrences.is_some()
    {
        fd.occurrences.clone_from(&cd.occurrences);
    }
    for child_attr in complex_attributes(child_def) {
        if let Some(diff) = child_attr.differential_path.as_deref() {
            let target = resolve_object_mut(flat_def, diff, copies)?
                .ok_or_else(|| FlattenError::UnresolvedDifferentialPath(diff.to_owned()))?;
            overlay_attribute(
                target.attributes.get_or_insert_default(),
                child_attr,
                level,
                copies,
            )?;
        } else {
            let attrs = complex_attributes_mut(flat_def);
            overlay_attribute(attrs, child_attr, level, copies)?;
        }
    }
    Ok(())
}

/// Overlay a single child `C_ATTRIBUTE` onto the base attribute list. Matches by
/// `rm_attribute_name`; a new attribute is added, an existing one has its
/// existence/cardinality overrides applied and its children overlaid.
#[expect(
    clippy::indexing_slicing,
    reason = "`pos` is the `Iterator::position` of the matching attribute in this very `base_attrs` vector — the let-else below returns when there is none, and nothing removes from the vector before the indexed accesses, so every index is in bounds by construction"
)]
fn overlay_attribute(
    base_attrs: &mut Vec<CAttribute>,
    child_attr: &CAttribute,
    level: usize,
    copies: &mut Copies,
) -> Result<(), FlattenError> {
    let Some(pos) = base_attrs
        .iter()
        .position(|a| a.rm_attribute_name == child_attr.rm_attribute_name)
    else {
        // ADD: a brand-new attribute — its children are new nodes.
        let mut added = child_attr.clone();
        added.differential_path = None;
        for c in added.children.iter_mut().flatten() {
            strip_sibling_order(c);
        }
        base_attrs.push(added);
        return Ok(());
    };
    // Existence override; `existence {0}` = attribute deletion (kept in the
    // flat form, stripped of children — see the module docs).
    if let Some(ex) = child_attr.existence.as_ref() {
        base_attrs[pos].existence = Some(ex.clone());
    }
    if let Some(card) = child_attr.cardinality.as_ref() {
        base_attrs[pos].cardinality = Some(card.clone());
    }
    base_attrs[pos].is_multiple = base_attrs[pos].is_multiple || child_attr.is_multiple;

    if child_attr
        .existence
        .as_ref()
        .is_some_and(MultiplicityInterval::is_prohibited)
    {
        base_attrs[pos].children = None;
        return Ok(());
    }
    overlay_children(&mut base_attrs[pos], child_attr, level, copies)
}

/// The overlay classification of one child object node against the flat parent.
enum Overlaid {
    /// Redefines the base node at `base_idx` (congruent id), overlaid form.
    Redef { base_idx: usize, node: CObject },
    /// A brand-new (extension) node.
    New { node: CObject },
}

/// Classify each child node in source order as a redefinition or an extension,
/// with its explicit sibling marker; a marker anchors every following node
/// until the next (`master09.04` L249).
#[expect(
    clippy::indexing_slicing,
    reason = "`base_idx` is a `find_congruent_idx` result over `base_nodes`, so it is in bounds by construction"
)]
fn classify_children(
    base_nodes: &[CObject],
    child_attr: &CAttribute,
    copies: &mut Copies,
) -> Result<Vec<(Overlaid, Option<SiblingOrder>)>, FlattenError> {
    let mut classified: Vec<(Overlaid, Option<SiblingOrder>)> = Vec::new();
    let mut redefined = BTreeSet::new();
    for child in child_attr.children.iter().flatten() {
        let marker = sibling_order(child).cloned();
        let overlaid = if let Some(base_idx) = find_congruent_idx(base_nodes, object_node_id(child))
        {
            // The first redefinition takes the place of the node, another one is a copy.
            if !redefined.insert(base_idx) {
                copies.count(&base_nodes[base_idx])?;
            }
            let node = overlay_node(&base_nodes[base_idx], child, copies)?;
            Overlaid::Redef { base_idx, node }
        } else {
            let mut node = child.clone();
            strip_sibling_order(&mut node);
            Overlaid::New { node }
        };
        classified.push((overlaid, marker));
    }
    Ok(classified)
}

/// Phase 1: every unmarked node at its default position, redefinitions in place
/// or cloned and extensions appended (`master09.04` L272, `master09.05`); run
/// redefinitions wait for phase 2.
#[expect(
    clippy::indexing_slicing,
    reason = "`split` is a `position(..).unwrap_or(len)` over `classified`, so `classified[..split]` is valid"
)]
fn place_default_nodes(
    base_attr: &CAttribute,
    base_nodes: &[CObject],
    classified: &[(Overlaid, Option<SiblingOrder>)],
    split: usize,
    copies: &mut Copies,
) -> Result<Vec<CObject>, TooManyCopies> {
    let mut work: Vec<CObject> = Vec::new();
    for (base_idx, base_node) in base_nodes.iter().enumerate() {
        let all_redefs = redef_nodes_for(classified, base_idx);
        if all_redefs.is_empty() {
            work.push(base_node.clone());
            continue;
        }
        let default_redefs = redef_nodes_for(&classified[..split], base_idx);
        if !clone_not_needed(base_node, base_attr, &all_redefs) {
            copies.count(base_node)?;
            work.push(base_node.clone());
        }
        for node in default_redefs {
            work.push(node.clone());
        }
    }
    for (o, _) in &classified[..split] {
        if let Overlaid::New { node } = o {
            work.push(node.clone());
        }
    }
    Ok(work)
}

/// Overlay one attribute's children: build the working list with redefinitions
/// and cloning, then insert the marked nodes at their anchors in dependency
/// order (`master09.04`, `master09.05`).
#[expect(
    clippy::indexing_slicing,
    reason = "every index here is in bounds by construction: `split` is a `position(..).unwrap_or(len)` so `classified[split..]` is valid, and `runs[i]` is guarded by the enclosing `i < runs.len()`"
)]
fn overlay_children(
    base_attr: &mut CAttribute,
    child_attr: &CAttribute,
    _level: usize,
    copies: &mut Copies,
) -> Result<(), FlattenError> {
    let base_nodes = base_attr.children.clone();

    let classified = classify_children(
        base_nodes.as_deref().unwrap_or_default(),
        child_attr,
        copies,
    )?;
    let split = classified
        .iter()
        .position(|(_, m)| m.is_some())
        .unwrap_or(classified.len());
    let mut work = place_default_nodes(
        base_attr,
        base_nodes.as_deref().unwrap_or_default(),
        &classified,
        split,
        copies,
    )?;

    // Phase 2: place the run-range nodes by their runs (dependency-ordered).
    let mut runs = build_runs(&classified[split..]);
    let mut progress = true;
    while !runs.is_empty() && progress {
        progress = false;
        let mut i = 0;
        while i < runs.len() {
            if let Some(at) = resolve_anchor(&work, &runs[i].anchor) {
                let run = runs.remove(i);
                insert_run(&mut work, at, run.nodes);
                progress = true;
            } else {
                i += 1;
            }
        }
    }
    // Any run whose anchor never resolved (dangling — VSSM is the phase-2
    // diagnostic) is appended at the end so no nodes are lost.
    for run in runs {
        let end = work.len();
        insert_run(&mut work, InsertAt::Index(end), run.nodes);
    }

    base_attr.children = openehr_base::containers::present(work);
    Ok(())
}

/// One anchored run of marked sibling nodes.
struct Run {
    anchor: SiblingOrder,
    nodes: Vec<CObject>,
}

/// The overlaid redefinition nodes among `items` that redefine base node
/// `base_idx`, in source order.
fn redef_nodes_for(items: &[(Overlaid, Option<SiblingOrder>)], base_idx: usize) -> Vec<&CObject> {
    items
        .iter()
        .filter_map(|(o, _)| match o {
            Overlaid::Redef { base_idx: bi, node } if *bi == base_idx => Some(node),
            _ => None,
        })
        .collect()
}

/// Build the runs from the run-range items (`master09.04` L249): an explicit
/// marker starts a run; each following un-marked node joins the current run
/// (the parser attaches the marker only to the first node of the run).
fn build_runs(run_items: &[(Overlaid, Option<SiblingOrder>)]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (o, m) in run_items {
        let node = match o {
            Overlaid::Redef { node, .. } | Overlaid::New { node } => node.clone(),
        };
        if let Some(marker) = m {
            runs.push(Run {
                anchor: marker.clone(),
                nodes: vec![node],
            });
        } else if let Some(last) = runs.last_mut() {
            last.nodes.push(node);
        }
        // A run-range node with no marker and no active run cannot occur — the
        // range begins at the first explicitly-marked node.
    }
    runs
}

/// Where to splice a run into the working list.
#[derive(Clone, Copy)]
enum InsertAt {
    Index(usize),
}

/// Resolve a sibling-order anchor to an insertion point in `work`
/// (`master09.04` L268-279): `before [X]` inserts before the first node
/// conforming to X, `after [X]` after the last such node.
fn resolve_anchor(work: &[CObject], anchor: &SiblingOrder) -> Option<InsertAt> {
    let matches: Vec<usize> = work
        .iter()
        .enumerate()
        .filter(|(_, n)| anchor_matches(object_node_id(n), &anchor.sibling_node_id))
        .map(|(i, _)| i)
        .collect();
    let idx = if anchor.is_before {
        *matches.first()?
    } else {
        *matches.last()?
    };
    Some(if anchor.is_before {
        InsertAt::Index(idx)
    } else {
        InsertAt::Index(idx + 1)
    })
}

/// A node id matches a sibling-order anchor id if it is identical or conforms to
/// it (the anchor id may have been redefined away — `master09.04` L274-279:
/// resolve to a currently-available conforming sibling).
pub(super) fn anchor_matches(node_id: &str, anchor_id: &str) -> bool {
    node_id == anchor_id || AdlCodeDefinitionsData::codes_conformant(node_id, anchor_id)
}

fn insert_run(work: &mut Vec<CObject>, at: InsertAt, nodes: Vec<CObject>) {
    let InsertAt::Index(mut idx) = at;
    idx = idx.min(work.len());
    for node in nodes {
        work.insert(idx, node);
        idx += 1;
    }
}

/// The AOM2 `clone_not_needed` predicate (`master09.05` §Single and Multiple
/// Specialisation, L316-323):
///
/// ```text
/// clone not needed = max effective_occurrences of object node in parent = 1 OR
///     object node in child is sole child of its parent, and has max occurrences = 1
/// ```
fn clone_not_needed(base_node: &CObject, base_attr: &CAttribute, redefs: &[&CObject]) -> bool {
    // A same-id redefinition (occurrences/prohibition/type change on the parent
    // node itself, not a split into new specialised siblings) is always in place —
    // the parent cannot be kept alongside a clone under the identical node id.
    if redefs
        .iter()
        .any(|n| object_node_id(n) == object_node_id(base_node))
    {
        return true;
    }
    // Case 1: max effective occurrences of the parent node == 1.
    if max_effective_occurrences(base_node, base_attr) == Some(1) {
        return true;
    }
    // Case 2: the child node is the sole redefinition of this parent and has an
    // explicit max occurrences of 1.
    if let [only] = redefs
        && child_occurrences(only).is_some_and(|o| !o.upper_unbounded && o.upper == Some(1))
    {
        return true;
    }
    false
}

/// The maximum effective occurrences of an object node under `attr`
/// (`master04.5` occurrences-inferencing rules): its explicit occurrences upper,
/// else the owning attribute's cardinality upper for a container, else 1 for a
/// single-valued attribute. `None` = unbounded (`*`).
fn max_effective_occurrences(node: &CObject, attr: &CAttribute) -> Option<i32> {
    if let Some(occ) = child_occurrences(node) {
        return if occ.upper_unbounded { None } else { occ.upper };
    }
    if attr.is_multiple {
        return attr
            .cardinality
            .as_ref()
            .filter(|c| !c.interval.upper_unbounded)
            .and_then(|c| c.interval.upper);
    }
    Some(1)
}

/// Overlay one child node onto its congruent base node (`master09.05`): two
/// `C_COMPLEX_OBJECT`s merge, a prohibited child strips the sub-structure, and
/// any other child replaces the node.
pub(crate) fn overlay_node(
    base: &CObject,
    child: &CObject,
    copies: &mut Copies,
) -> Result<CObject, FlattenError> {
    if let (
        CObject::CComplexObject(CComplexObject::CComplexObject(bp)),
        CObject::CComplexObject(CComplexObject::CComplexObject(cp)),
    ) = (base, child)
    {
        let mut out = bp.clone();
        out.node_id.clone_from(&cp.node_id);
        if !cp.rm_type_name.is_empty() {
            out.rm_type_name.clone_from(&cp.rm_type_name);
        }
        if cp.occurrences.is_some() {
            out.occurrences.clone_from(&cp.occurrences);
        }
        out.sibling_order = None;
        if out
            .occurrences
            .as_ref()
            .is_some_and(MultiplicityInterval::is_prohibited)
        {
            out.attributes = None;
            out.attribute_tuples = None;
            return Ok(CObject::CComplexObject(CComplexObject::CComplexObject(out)));
        }
        for ca in cp.attributes.iter().flatten() {
            // NOTE: AOM2 `C_ATTRIBUTE.path` reads a nested differential path from its owning object.
            if let Some(diff) = ca.differential_path.as_deref() {
                let snapshot = CComplexObject::CComplexObject(out.clone());
                let target = resolve_data_mut(&mut out, &snapshot, diff, copies)?
                    .ok_or_else(|| FlattenError::UnresolvedDifferentialPath(diff.to_owned()))?;
                overlay_attribute(target.attributes.get_or_insert_default(), ca, 0, copies)?;
            } else {
                overlay_attribute(out.attributes.get_or_insert_default(), ca, 0, copies)?;
            }
        }
        overlay_attribute_tuples(&mut out, cp.attribute_tuples.as_deref().unwrap_or_default());
        return Ok(CObject::CComplexObject(CComplexObject::CComplexObject(out)));
    }
    let mut node = child.clone();
    strip_sibling_order(&mut node);
    // NOTE: AOM2 C_OBJECT.occurrences is "Only set if it overrides the parent archetype", so a
    // node that states none keeps its parent's, the filler of a slot included.
    if child_occurrences(&node).is_none()
        && let Some(inherited) = child_occurrences(base)
    {
        set_occurrences(&mut node, inherited.clone());
    }
    Ok(node)
}

/// Overlays a child's `C_ATTRIBUTE_TUPLE`s onto the base's by member group: a
/// restated group replaces, others are kept or appended (`AOM2/master04.5`
/// §Conformance semantics: `C_SECOND_ORDER`; `ADL2/master09.05` §Tuple
/// Redefinition).
fn overlay_attribute_tuples(out: &mut CComplexObjectData, child: &[CAttributeTuple]) {
    // NOTE: no openEHR spec governs tuple overlay — `AOM2/master08` §Flattening
    // enumerates no second-order case; group-keyed merge is our own design, so
    // flattening never silently drops an inherited constraint.
    if child.is_empty() {
        return;
    }
    let mut merged: Vec<CAttributeTuple> = out
        .attribute_tuples
        .iter()
        .flatten()
        .map(|base| {
            child
                .iter()
                .find(|c| tuple_group_key(c) == tuple_group_key(base))
                .unwrap_or(base)
                .clone()
        })
        .collect();
    for added in child {
        if !merged
            .iter()
            .any(|m| tuple_group_key(m) == tuple_group_key(added))
        {
            merged.push(added.clone());
        }
    }
    out.attribute_tuples = openehr_base::containers::present(merged);
}

/// The sorted member-attribute group of a `C_ATTRIBUTE_TUPLE`, its overlay
/// identity (`AOM2/master04.5` §Conformance semantics: `C_ATTRIBUTE_TUPLE`).
fn tuple_group_key(tuple: &CAttributeTuple) -> Vec<&str> {
    let mut names = tuple_member_names(tuple);
    names.sort_unstable();
    names
}

// ── terminology merge ──────────────────────────────────────────────────────

/// Merge parent and child terminology for the flat form (`master09.07` to
/// `master09.10`): terms accumulate per language both define, value sets replace
/// by id, bindings override by (terminology, code).
fn merge_terminology(
    parent: &ArchetypeTerminology,
    child: &ArchetypeTerminology,
) -> ArchetypeTerminology {
    let mut flat = parent.clone();
    flat.is_differential = false;
    flat.concept_code.clone_from(&child.concept_code);
    flat.original_language.clone_from(&child.original_language);

    // The flat form has "those languages available in both the flat parent [...] and
    // the new specialisation" (`master09.07`).
    // NOTE: ADL2 §9.07 requires one common language: a child without one (VALC), or without a term, keeps the parent's.
    let shared: BTreeMap<_, _> = child
        .term_definitions
        .iter()
        .filter_map(|(lang, own)| {
            let mut terms = in_language(&parent.term_definitions, lang)?.clone();
            terms.extend(own.iter().map(|(code, term)| (code.clone(), term.clone())));
            Some((lang.clone(), terms))
        })
        .collect();
    if !shared.is_empty() {
        flat.term_definitions = shared;
    }

    // value_sets: union by id, child replaces the same id.
    if let Some(cvs) = &child.value_sets {
        let out = flat.value_sets.get_or_insert_with(BTreeMap::new);
        for (id, vs) in cvs {
            out.insert(id.clone(), vs.clone());
        }
    }

    // term_bindings: override by (terminology, code).
    if let Some(cbind) = &child.term_bindings {
        let out = flat.term_bindings.get_or_insert_with(BTreeMap::new);
        for (term_id, codes) in cbind {
            let inner = out.entry(term_id.clone()).or_default();
            for (code, uri) in codes {
                inner.insert(code.clone(), uri.clone());
            }
        }
    }

    flat
}

// ── archetype (re)construction ─────────────────────────────────────────────

/// Rebuild the flat archetype: clone `child`'s metadata, install the flattened
/// `definition` + `terminology`, append the child's rules to the parent's (rules
/// combine, `master09.06`), and mark it non-differential. The child's
/// `description` is kept verbatim (it replaces the parent's, `master09.08`).
fn rebuild_flat(
    child: &Archetype,
    definition: CComplexObject,
    terminology: ArchetypeTerminology,
) -> Archetype {
    match child {
        Archetype::AuthoredArchetype(inner) => {
            Archetype::AuthoredArchetype(Box::new(match inner.as_ref() {
                AuthoredArchetype::AuthoredArchetype(d) => {
                    let mut out = d.clone();
                    out.definition = definition;
                    out.terminology = Box::new(terminology);
                    out.is_differential = false;
                    AuthoredArchetype::AuthoredArchetype(out)
                }
                AuthoredArchetype::Template(t) => {
                    let mut out = t.clone();
                    out.definition = definition;
                    out.terminology = terminology;
                    out.is_differential = false;
                    AuthoredArchetype::Template(out)
                }
                AuthoredArchetype::OperationalTemplate(o) => {
                    let mut out = o.clone();
                    out.definition = definition;
                    out.terminology = terminology;
                    out.is_differential = false;
                    AuthoredArchetype::OperationalTemplate(out)
                }
            }))
        }
        Archetype::TemplateOverlay(t) => {
            let mut out = t.as_ref().clone();
            out.definition = definition;
            out.terminology = Box::new(terminology);
            out.is_differential = false;
            Archetype::TemplateOverlay(Box::new(out))
        }
    }
}

/// A level-0 archetype's flat form: itself with `is_differential = false`.
fn mark_flat(archetype: &Archetype) -> Archetype {
    let def = view(archetype).definition.clone();
    let term = view(archetype).terminology.clone();
    rebuild_flat(archetype, def, term)
}

// ── small helpers ──────────────────────────────────────────────────────────

/// The attribute list of a `C_COMPLEX_OBJECT`, materialised for an overlay.
fn complex_attributes_mut(cco: &mut CComplexObject) -> &mut Vec<CAttribute> {
    match cco {
        CComplexObject::CComplexObject(d) => d.attributes.get_or_insert_default(),
        CComplexObject::CArchetypeRoot(r) => r.attributes.get_or_insert_default(),
    }
}

fn set_complex_node_id(cco: &mut CComplexObject, id: String) {
    match cco {
        CComplexObject::CComplexObject(d) => d.node_id = id,
        CComplexObject::CArchetypeRoot(r) => r.node_id = id,
    }
}

/// The index of the base node congruent to `child_id` (same id or a parent of
/// it, `master09.02` §Path Congruence), preferring the deepest/most-specific
/// match. Primitive leaves (which carry no real node id) are matched by the same-
/// type fallback elsewhere, not here.
fn find_congruent_idx(base: &[CObject], child_id: &str) -> Option<usize> {
    if child_id.is_empty() {
        return None;
    }
    // Exact id first, then a specialisation (child_id conforms to base id).
    if let Some(i) = base.iter().position(|b| object_node_id(b) == child_id) {
        return Some(i);
    }
    base.iter().position(|b| {
        !object_node_id(b).is_empty()
            && AdlCodeDefinitionsData::codes_conformant(child_id, object_node_id(b))
    })
}
