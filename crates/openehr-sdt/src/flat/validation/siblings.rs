// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The constraints that stand beside each other in one container, and what
//! tells their instances apart.
//!
//! `LOCATABLE.archetype_node_id` says which constraint an instance node is of
//! and `name` is its runtime name (RM common
//! `master03-archetyped_package.adoc` §"The `LOCATABLE` class"), so a name
//! counts only between siblings of one id (BASE `master11-paths.adoc` §"Using a
//! Name-based Predicate").

use openehr_rm::v1_2::paths::{PathSegment, Predicate};

use super::compiled::Selector;
use crate::flat::rmpath;
use crate::flat::webtemplate::constraint::{WebTemplateArchetypeSlot, WebTemplateClosedAttribute};
use crate::flat::webtemplate::model::WebTemplateNode;

/// An object that shares its container and its id with another, by its path
/// relative to the Web Template node and its bounds.
pub(super) type Shared = (Vec<PathSegment>, (i32, i32));

/// The objects below `node` that share their container and their id, those the
/// Web Template has no node for among them.
pub(super) fn shared(node: &WebTemplateNode) -> Vec<Shared> {
    let own = node.aql_path.as_str();
    let relative = |path: &str| path.strip_prefix(own).map_or_default(rmpath::parse);
    node.shared_ids
        .iter()
        .map(|object| (relative(&object.path), object.occurrences))
        .collect()
}

/// The siblings of one Web Template node's constraint paths.
pub(crate) struct Siblings<'a> {
    /// Every path of the node, each relative to it.
    pub(super) paths: Vec<&'a [PathSegment]>,
    pub(super) shared: &'a [Shared],
    /// The closed attributes, each with its relative path.
    pub(super) closed: Vec<(&'a WebTemplateClosedAttribute, &'a [PathSegment])>,
}

impl Siblings<'_> {
    /// The names the siblings of `seg` in the container `before` carry, `seg`
    /// its own among them; `None` when no other one shares its id, or when
    /// their names do not differ.
    fn names(&self, before: &[PathSegment], seg: &PathSegment) -> Option<Vec<String>> {
        let id = seg.predicate.archetype_node_id.as_ref()?;
        let mut names: Vec<Option<&String>> = Vec::new();
        for path in &self.paths {
            let Some(other) = path.get(before.len()) else {
                continue;
            };
            let name = other.predicate.name_value.as_ref();
            if other.predicate.archetype_node_id.as_ref() == Some(id)
                && other.attribute == seg.attribute
                && !names.contains(&name)
                && path.starts_with(before)
            {
                names.push(name);
            }
        }
        (names.len() > 1).then(|| names.into_iter().flatten().cloned().collect())
    }

    /// Whether an open slot beside `seg` in the container `before` takes an
    /// instance of its archetype too.
    fn slot_takes(&self, before: &[PathSegment], seg: &PathSegment) -> bool {
        // A slot is filled by an archetype, whose id has dashes and an at-code none.
        let archetype = seg.predicate.archetype_node_id.as_ref();
        let Some(id) = archetype.filter(|id| id.contains('-')) else {
            return false;
        };
        let takes = |slots: &[WebTemplateArchetypeSlot], rm_type: &str| {
            slots.iter().any(|slot| slot.admits(rm_type, id))
        };
        self.closed.iter().any(|(closed, path)| {
            path.split_last().is_some_and(|(last, container)| {
                container == before && last.attribute == seg.attribute
            }) && closed
                .allowed_ids
                .iter()
                .zip(&closed.allowed_rm_types)
                .any(|(own, rm_type)| own == id && takes(&closed.slots, rm_type))
        })
    }

    /// The selector of the nodes `seg` constrains in the container `before`.
    ///
    /// Among siblings of one id told apart by name, a named one takes its name
    /// and the unnamed one the rest. Without one, `seg` takes every node under
    /// its id, whatever the name, but where a slot may hold the other.
    pub(super) fn identity(&self, before: &[PathSegment], seg: &PathSegment) -> Selector {
        match self.names(before, seg) {
            Some(_) if seg.predicate.name_value.is_some() => {
                Selector::with_fallback(seg, false, Vec::new())
            }
            Some(claimed) => Selector::with_fallback(seg, false, claimed),
            None if self.slot_takes(before, seg) => Selector::with_fallback(seg, true, Vec::new()),
            None => {
                let own = PathSegment {
                    attribute: seg.attribute.clone(),
                    predicate: Predicate {
                        name_value: None,
                        ..seg.predicate.clone()
                    },
                };
                Selector::with_fallback(&own, false, Vec::new())
            }
        }
    }

    /// The least and most nodes the objects at `path` hold between them, each its
    /// own (AOM 1.4 `master04-constraint_model_package.adoc` §occurrences);
    /// `None` when fewer than two stand there.
    pub(super) fn bounds(&self, path: &[PathSegment]) -> Option<(i32, i32)> {
        let mut held = self
            .shared
            .iter()
            .filter(|(own, _)| own == path)
            .map(|(_, bounds)| *bounds);
        let two = together(held.next()?, held.next()?);
        Some(held.fold(two, together))
    }
}

/// The sum of two occurrences, `-1` for no upper limit.
fn together((least, most): (i32, i32), (other_least, other_most): (i32, i32)) -> (i32, i32) {
    let most = if most == -1 || other_most == -1 {
        -1
    } else {
        most.saturating_add(other_most)
    };
    (least.saturating_add(other_least), most)
}
