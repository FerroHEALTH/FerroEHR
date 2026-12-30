// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Internal references, each replaced by an inline copy of the node it names
//! (`AM/docs/OPT2/master03-opt_raw.adoc` §Flattening).

use super::WriteError;
use super::assemble::{not_found, steps};
use super::path::{self, Step};
use crate::opt14::types::{CArchetypeRoot, CAttribute, CObject};

/// The most nodes the internal references of one definition may copy.
///
/// The specification sets no limit: this one is our own design. The largest of 797
/// operational templates read has 2 910 nodes in all, and the references of an archetype of
/// the Clinical Knowledge Manager copy 314 at most.
pub(super) const MAX_COPIED_NODES: usize = 20_000;

/// Replaces every internal reference of `root`, and of each archetype below it,
/// by an inline copy of the node it names in its own archetype.
///
/// # Errors
///
/// Returns a [`WriteError`] when a reference names no single node of its
/// archetype or one of its own ancestors, and when the copies hold too many nodes.
pub fn inline_internal_references(root: &mut CArchetypeRoot) -> Result<(), WriteError> {
    inline_in(root, &mut Copies::up_to(MAX_COPIED_NODES))
}

/// The references being replaced, and how many nodes may still be copied.
pub(super) struct Copies {
    active: Vec<Vec<Step>>,
    left: usize,
    limit: usize,
}

impl Copies {
    pub(super) const fn up_to(limit: usize) -> Self {
        Self {
            active: Vec::new(),
            left: limit,
            limit,
        }
    }

    /// Counts `object` and all below it as copied; `None` when that is over the limit.
    fn count(&mut self, object: &CObject) -> Option<()> {
        self.left = self.left.checked_sub(1)?;
        let attributes = match object {
            CObject::CArchetypeRoot(root) => root.attributes.as_slice(),
            _ => path::attributes(object).map_or(&[][..], Vec::as_slice),
        };
        let mut below = attributes.iter().flat_map(path::children);
        below.try_for_each(|child| self.count(child))
    }
}

/// [`inline_internal_references`] within what `copies` has left.
fn inline_in(root: &mut CArchetypeRoot, copies: &mut Copies) -> Result<(), WriteError> {
    if holds_reference(&root.attributes) {
        let original = root.attributes.clone();
        inline_internal_refs(
            &mut root.attributes,
            &Inlining {
                original: &original,
                archetype_id: &root.archetype_id.value,
            },
            &[],
            &[],
            copies,
        )?;
    }
    inline_below(&mut root.attributes, copies)
}

/// Whether an object of this archetype under `attributes` is a reference.
fn holds_reference(attributes: &[CAttribute]) -> bool {
    attributes.iter().flat_map(path::children).any(|child| {
        matches!(child, CObject::ArchetypeInternalRef(_))
            || path::attributes(child).is_some_and(|inner| holds_reference(inner))
    })
}

/// [`inline_in`] of each archetype under `attributes`.
fn inline_below(attributes: &mut [CAttribute], copies: &mut Copies) -> Result<(), WriteError> {
    for child in attributes.iter_mut().flat_map(path::children_mut) {
        if let CObject::CArchetypeRoot(root) = child {
            inline_in(root, copies)?;
        } else if let Some(inner) = path::attributes_mut(child) {
            inline_below(inner, copies)?;
        }
    }
    Ok(())
}

/// What an inline copy reads from: the archetype's own definition.
pub(super) struct Inlining<'a> {
    pub(super) original: &'a [CAttribute],
    pub(super) archetype_id: &'a str,
}

/// Replaces every `ARCHETYPE_INTERNAL_REF` below `attributes` by an inline
/// copy of its target (OPT2 `master03-opt_raw.adoc` §Flattening).
pub(super) fn inline_internal_refs(
    attributes: &mut [CAttribute],
    inlining: &Inlining<'_>,
    location: &[Step],
    origin: &[Step],
    copies: &mut Copies,
) -> Result<(), WriteError> {
    for attribute in attributes.iter_mut() {
        let name = path::attribute_name(attribute).to_owned();
        for child in path::children_mut(attribute).iter_mut() {
            let step = |node_id: &str| Step {
                attribute: name.clone(),
                node_id: (!node_id.is_empty()).then(|| node_id.to_owned()),
            };
            if let CObject::ArchetypeInternalRef(reference) = child {
                let here = [location, &[step(&reference.node_id)]].concat();
                let target = steps(inlining.archetype_id, &reference.target_path)?;
                if path::is_prefix(&target, origin) || copies.active.contains(&target) {
                    return Err(WriteError::RecursiveInternalRef {
                        archetype_id: inlining.archetype_id.to_owned(),
                        path: path::render(&here),
                        target: reference.target_path.clone(),
                    });
                }
                let named = path::object(inlining.original, &target)
                    .map_err(|e| not_found(inlining.archetype_id, &reference.target_path, e))?;
                copies
                    .count(named)
                    .ok_or_else(|| WriteError::TooManyCopies {
                        archetype_id: inlining.archetype_id.to_owned(),
                        limit: copies.limit,
                    })?;
                let mut copy = named.clone();
                // NOTE: ADL1.4 master05-cadl.adoc §Internal References: the referring node's
                // occurrences override the target's; a node id of its own names the copy.
                *path::occurrences_mut(&mut copy) = reference.occurrences.clone();
                if !reference.node_id.is_empty() {
                    reference.node_id.clone_into(path::node_id_mut(&mut copy));
                }
                copies.active.push(target.clone());
                if let Some(inner) = path::attributes_mut(&mut copy) {
                    inline_internal_refs(inner, inlining, &here, &target, copies)?;
                }
                copies.active.pop();
                *child = copy;
            } else {
                let here = [location, &[step(path::node_id(child))]].concat();
                let from = [origin, &[step(path::node_id(child))]].concat();
                if let Some(inner) = path::attributes_mut(child) {
                    inline_internal_refs(inner, inlining, &here, &from, copies)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Copies, inline_in};
    use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;

    use crate::opt14::types::{
        ArchetypeInternalRef, CArchetypeRoot, CAttribute, CComplexObject, CObject,
        CSingleAttribute, Intervalofinteger,
    };
    use crate::opt14_writer::WriteError;
    use crate::opt14_writer::path;

    fn once() -> Intervalofinteger {
        Intervalofinteger {
            lower_included: Some(true),
            upper_included: Some(true),
            lower_unbounded: false,
            upper_unbounded: false,
            lower: Some(1),
            upper: Some(1),
        }
    }

    fn root(attributes: Vec<CAttribute>) -> CArchetypeRoot {
        CArchetypeRoot {
            rm_type_name: "CLUSTER".to_owned(),
            occurrences: once(),
            node_id: "at0000".to_owned(),
            attributes,
            archetype_id: ArchetypeId {
                value: "openEHR-EHR-CLUSTER.references.v1".to_owned(),
            },
            template_id: None,
            term_definitions: Vec::new(),
            term_bindings: Vec::new(),
        }
    }

    fn attribute(name: &str, children: Vec<CObject>) -> CAttribute {
        CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: name.to_owned(),
            existence: once(),
            children,
        })
    }

    fn node(id: usize, attributes: Vec<CAttribute>) -> CObject {
        CObject::CComplexObject(CComplexObject {
            rm_type_name: "CLUSTER".to_owned(),
            occurrences: once(),
            node_id: format!("at{id:04}"),
            attributes,
        })
    }

    fn reference(target: &str) -> CObject {
        CObject::ArchetypeInternalRef(ArchetypeInternalRef {
            rm_type_name: "CLUSTER".to_owned(),
            occurrences: once(),
            node_id: String::new(),
            target_path: target.to_owned(),
        })
    }

    /// Three nodes: one with nothing below it, and two that each refer twice to the one
    /// before. The references copy 2 nodes for the second and 2 times 5 for the third.
    fn doubling() -> CArchetypeRoot {
        let twice = |id: usize| {
            let target = format!("/items[at{:04}]", id - 1);
            node(
                id,
                vec![attribute(
                    "items",
                    vec![reference(&target), reference(&target)],
                )],
            )
        };
        root(vec![attribute(
            "items",
            vec![node(1, Vec::new()), twice(2), twice(3)],
        )])
    }

    #[test]
    fn as_many_copies_as_the_limit_are_made() {
        let mut root = doubling();
        inline_in(&mut root, &mut Copies::up_to(12)).expect("twelve nodes are copied");
        let mut nodes = Copies::up_to(100);
        nodes
            .count(&CObject::CArchetypeRoot(root))
            .expect("fewer than a hundred nodes");
        assert_eq!(100 - nodes.left, 1 + 1 + 3 + 7);
    }

    #[test]
    fn one_copy_over_the_limit_is_refused() {
        let refused = inline_in(&mut doubling(), &mut Copies::up_to(11));
        assert!(matches!(
            refused,
            Err(WriteError::TooManyCopies { limit: 11, .. })
        ));
    }

    #[test]
    fn a_reference_by_position_copies_the_member_there() {
        let mut root = root(vec![
            attribute("items", vec![node(1, Vec::new()), node(2, Vec::new())]),
            attribute("details", vec![reference("/items[2]")]),
        ]);
        inline_in(&mut root, &mut Copies::up_to(1)).expect("the second member is there");
        let copied = root
            .attributes
            .get(1)
            .and_then(|a| path::children(a).first());
        assert_eq!(copied.map(path::node_id), Some("at0002"));
        for nowhere in ["/items[0]", "/items[3]"] {
            root.attributes
                .push(attribute("other", vec![reference(nowhere)]));
            let refused = inline_in(&mut root, &mut Copies::up_to(1));
            assert!(matches!(
                refused,
                Err(WriteError::PathNotFound { found: 0, .. })
            ));
            root.attributes.pop();
        }
    }
}
