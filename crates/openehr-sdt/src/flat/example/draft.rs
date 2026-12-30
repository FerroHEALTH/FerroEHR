// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FLAT document an example is built from, while the template is walked.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde_json::{Map, Value};

use super::is_unsatisfiable_leaf;
use crate::flat::error::FlatError;
use crate::flat::path::{MAX_SEGMENTS, halves};
use crate::flat::room::{MAX_ANSWER_BYTES, Room};
use crate::flat::sim::flat::parse_flat_within;
use crate::flat::sim::{MAX_NODES, SimDocument};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The most steps the walk of one example takes (no openEHR spec governs this: our own
/// resource bound).
pub(in crate::flat) const MAX_STEPS: usize = 4_000_000;

/// How many bytes of paths and ids one step reads.
const STEP_BYTES: usize = 1024;

/// The steps of one walk over the children of `node`, whose key is `prefix`.
///
/// Each child is read once, and again for each cardinality and each attribute with an
/// existence; in an interval each child also looks at its siblings and their units. The build
/// that follows reads each structural stub once for each instance.
fn steps_over(node: &WebTemplateNode, prefix: &str) -> usize {
    let (mut read, mut units) = (1_usize, 0);
    for child in &node.children {
        let named = prefix.len() + child.aql_path.len() + child.id.len();
        read += named.div_ceil(STEP_BYTES);
        units += child
            .inputs
            .iter()
            .map(|input| input.list.len())
            .sum::<usize>();
    }
    let siblings = if node.rm_type.starts_with("DV_INTERVAL<") {
        node.children
            .len()
            .saturating_mul(units + node.children.len())
    } else {
        0
    };
    read.saturating_mul(1 + node.cardinalities.len() + node.existence.len())
        .saturating_add(siblings)
        .saturating_add(node.null_constraints.len())
        .saturating_add(node.structural_stubs.len())
}

/// The entries of an example, in the order the walk writes them.
///
/// It holds no more than [`MAX_ANSWER_BYTES`], no key of more than [`MAX_SEGMENTS`], and is
/// made in at most [`MAX_STEPS`]: from the first entry over a limit on it takes none, and
/// [`into_document`](Self::into_document) refuses the whole.
pub(in crate::flat) struct Draft {
    entries: Vec<(String, Value)>,
    room: Room,
    refused: Option<FlatError>,
    empty: HashSet<Visit>,
    steps: Room,
    leaves: HashMap<*const WebTemplateNode, Option<Leaf>>,
    unsatisfiable: HashMap<*const WebTemplateNode, bool>,
}

/// The entries a leaf wrote first, and how much of their keys names the place.
struct Leaf {
    entries: Range<usize>,
    base: usize,
}

/// One way to walk a node, by all that decides whether an entry comes of it.
///
/// The template and the detail level are those of the draft, and the prefix and the
/// instance index only name the entries. A node below an optional one is left out of a
/// `Required` example, at whatever depth it stands.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Visit {
    node: *const WebTemplateNode,
    below_optional: bool,
    force: bool,
}

impl Visit {
    /// The walk of `node`, `force`d or not, below `opt_depth` optional nodes.
    pub(super) const fn of(node: &WebTemplateNode, opt_depth: usize, force: bool) -> Self {
        Self {
            node: std::ptr::from_ref(node),
            below_optional: opt_depth > 0,
            force,
        }
    }
}

impl Draft {
    /// A draft without an entry, with room for `bytes` and a walk of `steps`.
    pub(super) fn within(bytes: usize, steps: usize) -> Self {
        Self {
            entries: Vec::new(),
            room: Room::of(bytes),
            refused: None,
            empty: HashSet::new(),
            steps: Room::of(steps),
            leaves: HashMap::new(),
            unsatisfiable: HashMap::new(),
        }
    }

    /// A draft without an entry.
    pub(super) fn new() -> Self {
        Self::within(MAX_ANSWER_BYTES, MAX_STEPS)
    }

    /// Adds the entry `key`; a later one of the same key replaces it.
    pub(super) fn insert(&mut self, key: String, value: Value) {
        if self.refused.is_some() {
            return;
        }
        let text = value.as_str().map_or(0, str::len);
        let bytes = size_of::<(String, Value)>() + key.len() + text;
        let (limit, of) = if halves(&key).0.split('/').count() > MAX_SEGMENTS {
            (MAX_SEGMENTS, "segments in one key")
        } else if self.room.take(bytes) {
            self.entries.push((key, value));
            return;
        } else {
            (self.room.limit(), "bytes")
        };
        self.refused = Some(too_large(&key, limit, of));
    }

    /// Whether `visit` needs no walk: an earlier one gave no entry, or the draft takes none.
    pub(super) fn gives_nothing(&self, visit: &Visit) -> bool {
        self.refused.is_some() || self.empty.contains(visit)
    }

    /// Keeps that `visit` gave no entry.
    pub(super) fn gave_nothing(&mut self, visit: Visit) {
        self.empty.insert(visit);
    }

    /// Takes `steps` of the walk at `key`; `false` once it has taken more than it may.
    pub(super) fn steps(&mut self, steps: usize, key: &str) -> bool {
        let fits = self.steps.take(steps);
        if !fits && self.refused.is_none() {
            self.refused = Some(too_large(key, self.steps.limit(), "steps of its walk"));
        }
        fits
    }

    /// Takes the steps of a walk over the children of `node`, whose key is `prefix`.
    pub(super) fn goes_over(&mut self, node: &WebTemplateNode, prefix: &str) -> bool {
        self.steps(steps_over(node, prefix), prefix)
    }

    /// Writes at `base` what the leaf `node` wrote first, so that its value is made once.
    ///
    /// `Some(false)` for a node known to write no value of its own, `None` for one not
    /// asked yet.
    pub(super) fn again(&mut self, node: &WebTemplateNode, base: &str) -> Option<bool> {
        let Some(leaf) = self.leaves.get(&std::ptr::from_ref(node))? else {
            return Some(false);
        };
        let (entries, named) = (leaf.entries.clone(), leaf.base);
        for index in entries {
            let entry = self.entries.get(index).and_then(|(key, value)| {
                let key = format!("{base}{}", key.get(named..)?);
                Some((key, value.clone()))
            });
            if let Some((key, value)) = entry {
                self.insert(key, value);
            }
        }
        Some(true)
    }

    /// Keeps that the leaf `node` wrote at `base` what came after the first `before`
    /// entries, or, where `wrote` is false, no value of its own.
    pub(super) fn keep(&mut self, node: &WebTemplateNode, base: &str, before: usize, wrote: bool) {
        let leaf = wrote.then_some(Leaf {
            entries: before..self.entries.len(),
            base: base.len(),
        });
        self.leaves.insert(std::ptr::from_ref(node), leaf);
    }

    /// Whether the leaf `node` has no value to give, found out once.
    pub(super) fn unsatisfiable(&mut self, node: &WebTemplateNode) -> bool {
        *self
            .unsatisfiable
            .entry(std::ptr::from_ref(node))
            .or_insert_with(|| is_unsatisfiable_leaf(node))
    }

    /// How many entries were written so far.
    pub(super) const fn written(&self) -> usize {
        self.entries.len()
    }

    /// The keys written after the first `written` entries.
    pub(super) fn keys_since(&self, written: usize) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .skip(written)
            .map(|(key, _)| key.as_str())
    }

    /// The steps the walk has taken so far.
    #[cfg(test)]
    pub(in crate::flat) const fn walked(&self) -> usize {
        self.steps.taken()
    }

    /// The entries as a FLAT document.
    ///
    /// # Errors
    /// [`FlatError::ExampleTooLarge`] when they went over a limit.
    pub(in crate::flat) fn into_flat(self) -> Result<Map<String, Value>, FlatError> {
        match self.refused {
            Some(refused) => Err(refused),
            None => Ok(self.entries.into_iter().collect()),
        }
    }

    /// The entries as the simplified tree the build reads.
    ///
    /// # Errors
    /// [`FlatError::ExampleTooLarge`] when they went over a limit or make more than
    /// [`MAX_NODES`] nodes, and as [`parse_flat_within`] for a key that does not read.
    pub(in crate::flat) fn into_document(self) -> Result<SimDocument, FlatError> {
        let nodes = Room::of(MAX_NODES);
        parse_flat_within(&self.into_flat()?, &nodes).map_err(|error| match error {
            FlatError::MalformedPath { path, .. } if nodes.check().is_err() => {
                too_large(&path, MAX_NODES, "nodes")
            }
            error => error,
        })
    }
}

/// The refusal of an example with more than `limit` of what `of` names, at the FLAT `key`.
pub(super) fn too_large(key: &str, limit: usize, of: &'static str) -> FlatError {
    /// The most characters of the key the refusal states.
    const STATED: usize = 128;
    let mut path: String = key.chars().take(STATED).collect();
    if path.len() < key.len() {
        path.push_str("...");
    }
    FlatError::ExampleTooLarge { path, limit, of }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// What `draft` is refused for.
    fn refusal(draft: Draft) -> Option<&'static str> {
        match draft.into_document() {
            Err(FlatError::ExampleTooLarge { of, .. }) => Some(of),
            _ => None,
        }
    }

    #[test]
    fn a_draft_at_its_limits_is_a_document() {
        let mut draft = Draft::new();
        draft.insert(vec!["a"; MAX_SEGMENTS].join("/"), json!("x"));
        assert!(draft.into_document().is_ok());
    }

    #[test]
    fn a_draft_over_its_bytes_takes_no_more() {
        let mut draft = Draft::within(200, 1);
        draft.insert("a/b".to_owned(), json!("x"));
        draft.insert("a/c".to_owned(), json!("x".repeat(200)));
        draft.insert("a/d".to_owned(), json!("x"));
        assert_eq!(draft.written(), 1);
        assert_eq!(refusal(draft), Some("bytes"));
    }

    #[test]
    fn a_key_of_too_many_segments_is_refused() {
        let mut draft = Draft::new();
        draft.insert(vec!["a"; MAX_SEGMENTS + 1].join("/"), json!("x"));
        assert_eq!(refusal(draft), Some("segments in one key"));
    }

    #[test]
    fn a_draft_of_too_many_nodes_is_refused() {
        let mut draft = Draft::new();
        for i in 0..5 {
            draft.insert(format!("a/b{i}:60000"), json!("x"));
        }
        assert_eq!(refusal(draft), Some("nodes"));
    }
}
