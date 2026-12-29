// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The archetype-conformance walk plan: the template-static constraint paths
//! parsed once by [`prepare_walk`]. No openEHR spec governs it: our own design.

use openehr_rm::v1_2::paths::PathSegment;

use super::SiblingNameIndex;
use super::compiled::{Compiled, Compiler};
use crate::flat::rmpath;
use crate::flat::webtemplate::model::WebTemplateNode;

/// A pre-parsed walk plan for one [`WebTemplateNode`].
#[derive(Debug, Clone)]
pub(crate) struct NodeWalk {
    /// Per-step id-only name fallback over every template path under this node
    /// ([`rmpath::NameFallback`]), so a step whose name conjunct a renamed
    /// instance does not match still reaches it when the name is redundant.
    pub(crate) name_fallback: rmpath::NameFallback,
    /// Each child's path relative to this node ([`rmpath::relative`]),
    /// index-aligned with [`WebTemplateNode::children`], for the FLAT build
    /// and flatten.
    pub(crate) child_segments: Vec<Vec<PathSegment>>,
    /// Per child, the names its siblings claim at each step of its path
    /// ([`rmpath::claimed_names`]), for the FLAT flatten.
    pub(crate) claimed_names: Vec<rmpath::ClaimedNames>,
    /// Per child, the template's record of each structural wrapper its
    /// relative path passes ([`crate::flat::build::wrapper_types`]); empty
    /// when the plan was built without the template's slots.
    pub(crate) child_wrappers: Vec<Vec<crate::flat::build::WrapperFacts>>,
    /// The node's `aqlPath` the cached paths, wrappers and stub paths were
    /// computed from, so a tree changed after preparation is read afresh.
    pub(crate) aql_path: String,
    /// Each child's `aqlPath` its cached path and wrappers were computed
    /// from, index-aligned with [`WebTemplateNode::children`].
    pub(crate) child_paths: Vec<String>,
    /// Per structural stub (index-aligned with
    /// [`WebTemplateNode::structural_stubs`]), its path when the plan was
    /// built and the path of the object it constrains relative to this node;
    /// `None` for a stub path that names no owner.
    pub(crate) stub_segments: Vec<Option<(String, Vec<PathSegment>)>>,
    /// The [`slots_fingerprint`] of the template the wrappers were computed
    /// from.
    pub(crate) slots_fingerprint: u64,
    /// The constraint paths compiled for the conformance walk.
    pub(crate) compiled: Compiled,
}

impl NodeWalk {
    /// The cached path from `parent` (this plan's node) to its child `index`,
    /// when it was computed from the paths the two nodes carry now.
    pub(crate) fn segments_of(
        &self,
        parent: &WebTemplateNode,
        index: usize,
        child: &WebTemplateNode,
    ) -> Option<&[PathSegment]> {
        let fresh = self.aql_path == parent.aql_path
            && self.child_paths.get(index) == Some(&child.aql_path);
        fresh
            .then(|| self.child_segments.get(index).map(Vec::as_slice))
            .flatten()
    }

    /// The cached wrapper facts of child `index`, when computed from the
    /// paths the nodes carry now and from slots of `slots_fingerprint`.
    pub(crate) fn wrappers_of(
        &self,
        parent: &WebTemplateNode,
        index: usize,
        child: &WebTemplateNode,
        slots_fingerprint: u64,
    ) -> Option<&[crate::flat::build::WrapperFacts]> {
        (self.slots_fingerprint == slots_fingerprint
            && self.segments_of(parent, index, child).is_some())
        .then(|| self.child_wrappers.get(index).map(Vec::as_slice))
        .flatten()
    }
}

impl NodeWalk {
    /// The cached path from `node` (this plan's node) to the object its
    /// structural stub `index` constrains, when computed from the paths the
    /// node and the stub carry now.
    pub(crate) fn stub_segments_of(
        &self,
        node: &WebTemplateNode,
        index: usize,
        stub_path: &str,
    ) -> Option<&[PathSegment]> {
        let (path, segments) = self.stub_segments.get(index)?.as_ref()?;
        (self.aql_path == node.aql_path && path == stub_path).then_some(segments.as_slice())
    }
}

/// The path from a node at `aql_path` to the object the structural stub at
/// `stub_path` constrains (`{owner}/{attr}`); `None` when the stub path does
/// not end in `attr`.
pub(crate) fn stub_segments(
    aql_path: &str,
    stub_path: &str,
    attr: &str,
) -> Option<Vec<PathSegment>> {
    let owner = stub_path.strip_suffix(attr)?.strip_suffix('/')?;
    Some(rmpath::relative(aql_path, owner))
}

/// A fingerprint of every hoisted-wrapper slot of the tree under `node`, in
/// tree order.
pub(crate) fn slots_fingerprint(node: &WebTemplateNode) -> u64 {
    use std::hash::{Hash, Hasher};
    fn feed(node: &WebTemplateNode, hasher: &mut std::hash::DefaultHasher) {
        for slot in &node.slots {
            slot.path.hash(hasher);
            slot.rm_type.hash(hasher);
            slot.name.hash(hasher);
        }
        for child in &node.children {
            feed(child, hasher);
        }
    }
    let mut hasher = std::hash::DefaultHasher::new();
    feed(node, &mut hasher);
    hasher.finish()
}

/// A sibling group of `WebTemplate` children sharing one `aqlPath` (a single
/// node, or a set of polymorphic type alternatives).
struct ChildGroup {
    /// Indices into [`WebTemplateNode::children`] of the group's members.
    members: Vec<usize>,
    /// The group's `aqlPath` parsed relative to the parent node's `aqlPath`; an
    /// empty vec means the child path is not a strict extension of the parent's
    /// (or equals it) — the walk skips such a group.
    segments: Vec<PathSegment>,
}

/// A group of hoisted-wrapper slot constraints sharing one absolute path.
struct SlotGroup<'a> {
    /// The allowed RM types (first-seen order — the `join(", ")` message order).
    allowed: Vec<String>,
    /// The group's occurrence bounds, its members' taken [`together`].
    occurrences: Option<(i32, i32)>,
    /// The absolute slot path (the violation path the walk pushes).
    path: &'a str,
    /// The slot path parsed relative to the node's `aqlPath` (empty = not an
    /// extension; the walk skips it).
    segments: Vec<PathSegment>,
}

impl SlotGroup<'_> {
    /// Whether the last object `segments` identify is this hoisted wrapper, as for
    /// `events[at0002]/offset`, an attribute of the wrapper's own.
    fn wraps(&self, segments: &[PathSegment]) -> bool {
        !self.segments.is_empty()
            && segments
                .strip_prefix(self.segments.as_slice())
                .is_some_and(|own| {
                    !own.is_empty() && own.iter().all(|step| step.predicate.is_empty())
                })
    }
}

impl NodeWalk {
    /// Build the walk plan for `node` from its (final, post-compaction) constraint
    /// vectors and children. Parses each constraint path once.
    #[expect(
        clippy::indexing_slicing,
        reason = "`gi` is either an index already recorded in the `child_idx` map or `next == len` immediately after the matching `push`, so `child_groups[gi]` is in bounds by construction"
    )]
    pub(crate) fn build(node: &WebTemplateNode) -> Self {
        let aql = node.aql_path.as_str();

        // Child groups: iterate children in order, grouping by `aqlPath`.
        let mut child_groups: Vec<ChildGroup> = Vec::new();
        let mut child_idx: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for (i, child) in node.children.iter().enumerate() {
            let key = child.aql_path.as_str();
            let next = child_groups.len();
            let gi = *child_idx.entry(key).or_insert(next);
            if gi == next {
                let segments = key.strip_prefix(aql).map_or_default(rmpath::parse);
                child_groups.push(ChildGroup {
                    members: Vec::new(),
                    segments,
                });
            }
            child_groups[gi].members.push(i);
        }
        let slot_groups = slot_groups(node);
        // A hoisted event may share its id with one that stays a node, so the
        // names are told apart over both.
        let siblings = || {
            let children = child_groups.iter().map(|g| g.segments.as_slice());
            children.chain(slot_groups.iter().map(|g| g.segments.as_slice()))
        };
        let names = sibling_index_from_segments(siblings());
        let name_fallback = rmpath::name_fallback_from_segments(siblings());

        let rel = |p: &str| p.strip_prefix(aql).map_or_default(rmpath::parse);
        let existence: Vec<_> = node.existence.iter().map(|e| rel(&e.path)).collect();
        let cardinalities: Vec<_> = node.card_all.iter().map(|c| rel(&c.path)).collect();
        let closed: Vec<_> = node
            .closed_attributes
            .iter()
            .map(|c| rel(&c.path))
            .collect();

        let mut paths = Compiler::new(&name_fallback);
        for group in &child_groups {
            let wrapped = slot_groups.iter().any(|slot| slot.wraps(&group.segments));
            paths.group(
                &group.segments,
                &names,
                &group.members,
                &node.children,
                wrapped,
            );
        }
        for group in &slot_groups {
            paths.slot(
                &group.segments,
                &names,
                group.allowed.clone(),
                group.path,
                group.occurrences,
            );
        }
        for (ex, segs) in node.existence.iter().zip(&existence) {
            paths.existence(ex, segs);
        }
        for segs in &cardinalities {
            paths.cardinality(segs);
        }
        for (ca, segs) in node.closed_attributes.iter().zip(&closed) {
            paths.closed(ca, segs);
        }
        let compiled = paths.finish();

        let child_segments: Vec<_> = node
            .children
            .iter()
            .map(|c| rmpath::relative(aql, &c.aql_path))
            .collect();
        Self {
            claimed_names: rmpath::claimed_names(&child_segments),
            name_fallback,
            child_segments,
            child_wrappers: Vec::new(),
            aql_path: aql.to_owned(),
            child_paths: node.children.iter().map(|c| c.aql_path.clone()).collect(),
            stub_segments: node
                .structural_stubs
                .iter()
                .map(|stub| {
                    stub_segments(aql, &stub.path, &stub.attr).map(|segs| (stub.path.clone(), segs))
                })
                .collect(),
            slots_fingerprint: 0,
            compiled,
        }
    }
}

/// The hoisted-wrapper slots of `node` grouped by absolute path, in first-seen
/// order.
fn slot_groups(node: &WebTemplateNode) -> Vec<SlotGroup<'_>> {
    let mut groups: indexmap::IndexMap<&str, SlotGroup<'_>> = indexmap::IndexMap::new();
    for slot in &node.slots {
        let path = slot.path.as_str();
        groups
            .entry(path)
            .and_modify(|group| {
                group.occurrences = together(group.occurrences, slot.occurrences);
            })
            .or_insert_with(|| SlotGroup {
                allowed: Vec::new(),
                occurrences: slot.occurrences,
                path,
                segments: path
                    .strip_prefix(node.aql_path.as_str())
                    .map_or_default(rmpath::parse),
            })
            .allowed
            .push(slot.rm_type.clone());
    }
    groups.into_values().collect()
}

/// The bounds of what two constraints of one path hold between them: neither is
/// asked for alone, and each allows its own (`-1` for no upper limit).
fn together(a: Option<(i32, i32)>, b: Option<(i32, i32)>) -> Option<(i32, i32)> {
    let ((least, most), (other_least, other_most)) = a.zip(b)?;
    let most = if most == -1 || other_most == -1 {
        -1
    } else {
        most.saturating_add(other_most)
    };
    Some((least.min(other_least), most))
}

/// Build the name-based sibling routing index from parsed relative sibling
/// paths: identities siblings share under different names, or one of them under
/// none, with their explicit `name/value` constraints. Paths into one sibling,
/// as to the `time` and the `offset` of an event, spell it alike and count once.
fn sibling_index_from_segments<'a>(
    groups: impl Iterator<Item = &'a [PathSegment]>,
) -> SiblingNameIndex {
    let mut acc: std::collections::HashMap<(String, String), Vec<Option<String>>> =
        std::collections::HashMap::new();
    for segs in groups {
        let Some(id_seg) = segs.iter().rfind(|s| !s.predicate.is_empty()) else {
            continue;
        };
        let Some(id) = &id_seg.predicate.archetype_node_id else {
            continue;
        };
        let names = acc
            .entry((id_seg.attribute.clone(), id.clone()))
            .or_default();
        if !names.contains(&id_seg.predicate.name_value) {
            names.push(id_seg.predicate.name_value.clone());
        }
    }
    acc.into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(k, names)| (k, names.into_iter().flatten().collect()))
        .collect()
}

/// Populate the walk plan on `node` and every descendant.
pub(crate) fn prepare_walk(node: &mut WebTemplateNode) {
    let mut slots = Vec::new();
    crate::flat::build::collect_slot_types(node, &mut slots);
    let fingerprint = slots_fingerprint(node);
    prepare(node, &slots, fingerprint);
}

/// [`prepare_walk`] under the template's hoisted wrappers `slots`, whose
/// [`slots_fingerprint`] is `fingerprint`.
fn prepare(node: &mut WebTemplateNode, slots: &[crate::flat::build::SlotType], fingerprint: u64) {
    let mut plan = NodeWalk::build(node);
    plan.slots_fingerprint = fingerprint;
    plan.child_wrappers = node
        .children
        .iter()
        .zip(&plan.child_segments)
        .map(|(child, rel)| crate::flat::build::wrapper_types(&child.aql_path, rel.len(), slots))
        .collect();
    node.walk = Some(Box::new(plan));
    for child in node
        .children
        .iter_mut()
        .chain(node.alternatives.iter_mut())
        .chain(node.null_constraints.iter_mut())
    {
        prepare(child, slots, fingerprint);
    }
}
