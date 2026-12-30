// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Internal references, each replaced by an inline copy of the node it names
//! (`AM/docs/OPT2/master03-opt_raw.adoc` §Flattening).

use super::WriteError;
use super::assemble::{not_found, steps};
use super::path::{self, Step};
use crate::opt14::types::{CArchetypeRoot, CAttribute, CObject};

/// Replaces every internal reference of `root`, and of each archetype below it,
/// by an inline copy of the node it names in its own archetype.
///
/// # Errors
///
/// Returns a [`WriteError`] when a reference names no single node of its
/// archetype or one of its own ancestors.
pub fn inline_internal_references(root: &mut CArchetypeRoot) -> Result<(), WriteError> {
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
            &mut Vec::new(),
        )?;
    }
    inline_below(&mut root.attributes)
}

/// Whether an object of this archetype under `attributes` is a reference.
fn holds_reference(attributes: &[CAttribute]) -> bool {
    attributes.iter().flat_map(path::children).any(|child| {
        matches!(child, CObject::ArchetypeInternalRef(_))
            || path::attributes(child).is_some_and(|inner| holds_reference(inner))
    })
}

/// [`inline_internal_references`] of each archetype under `attributes`.
fn inline_below(attributes: &mut [CAttribute]) -> Result<(), WriteError> {
    for child in attributes.iter_mut().flat_map(path::children_mut) {
        if let CObject::CArchetypeRoot(root) = child {
            inline_internal_references(root)?;
        } else if let Some(inner) = path::attributes_mut(child) {
            inline_below(inner)?;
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
    active: &mut Vec<Vec<Step>>,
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
                if path::is_prefix(&target, origin) || active.contains(&target) {
                    return Err(WriteError::RecursiveInternalRef {
                        archetype_id: inlining.archetype_id.to_owned(),
                        path: path::render(&here),
                        target: reference.target_path.clone(),
                    });
                }
                let mut copy = path::object(inlining.original, &target)
                    .map_err(|e| not_found(inlining.archetype_id, &reference.target_path, e))?
                    .clone();
                // NOTE: ADL1.4 master05-cadl.adoc §Internal References: the referring node's
                // occurrences override the target's; a node id of its own names the copy.
                *path::occurrences_mut(&mut copy) = reference.occurrences.clone();
                if !reference.node_id.is_empty() {
                    reference.node_id.clone_into(path::node_id_mut(&mut copy));
                }
                active.push(target.clone());
                if let Some(inner) = path::attributes_mut(&mut copy) {
                    inline_internal_refs(inner, inlining, &here, &target, active)?;
                }
                active.pop();
                *child = copy;
            } else {
                let here = [location, &[step(path::node_id(child))]].concat();
                let from = [origin, &[step(path::node_id(child))]].concat();
                if let Some(inner) = path::attributes_mut(child) {
                    inline_internal_refs(inner, inlining, &here, &from, active)?;
                }
            }
        }
    }
    Ok(())
}
