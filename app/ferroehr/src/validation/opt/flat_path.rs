// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a path names a node of a flattened template: the second kind of key a
//! term binding may have, "a path that is valid in the flat archetype"
//! (`AOM2/master07-terminology_package.adoc`, VTTBK).
//!
//! An OPT 1.4 keeps the paths of each archetype it was built from, so a path is
//! looked up from the root of the template and from the root of every archetype in
//! it. What the template leaves open is not judged further: an attribute without a
//! constraint, and a node without constrained attributes, may hold anything the
//! reference model admits there.

use openehr_its::opt14::types::{CArchetypeRoot, CAttribute, CObject};
use openehr_rm::v1_2::model;
use openehr_rm::v1_2::paths::{PathSegment, RmPath};

use super::rm_conformance::declared_beside_the_model;
use super::{NodeView, attribute_children, attribute_name};

/// Whether `path` names a node below one of `roots`; `false` for a text that is no
/// path.
pub(super) fn names_a_node(path: &str, roots: &[&CArchetypeRoot]) -> bool {
    path.parse::<RmPath>().is_ok_and(|path| {
        roots
            .iter()
            .any(|root| resolves(&path.segments, &root.rm_type_name, &root.attributes))
    })
}

/// Whether `segments` lead to a node below an object of `rm_type` constrained by
/// `attributes`.
fn resolves(segments: &[PathSegment], rm_type: &str, attributes: &[CAttribute]) -> bool {
    let Some((segment, rest)) = segments.split_first() else {
        return true;
    };
    let mut constrained = attributes
        .iter()
        .filter(|attribute| attribute_name(attribute) == segment.attribute)
        .peekable();
    if constrained.peek().is_none() {
        let class = rm_type.split('<').next().unwrap_or(rm_type).trim();
        return model::attribute(class, &segment.attribute).is_some()
            || declared_beside_the_model(class, &segment.attribute);
    }
    constrained.any(|attribute| {
        let children = attribute_children(attribute);
        children.is_empty()
            || children.iter().any(|child| {
                let view = NodeView::of(child);
                is_the_node(segment, child, view.node_id)
                    && (rest.is_empty()
                        || view.attributes.is_empty()
                        || resolves(rest, view.rm_type, view.attributes))
            })
    })
}

/// Whether `child` is the node the predicate of `segment` names, by its node id or,
/// at an archetype root, by its archetype id; any child without a predicate.
fn is_the_node(segment: &PathSegment, child: &CObject, node_id: &str) -> bool {
    segment
        .predicate
        .archetype_node_id
        .as_deref()
        .is_none_or(|named| {
            named == node_id
                || matches!(child, CObject::CArchetypeRoot(root) if root.archetype_id.value == named)
        })
}
