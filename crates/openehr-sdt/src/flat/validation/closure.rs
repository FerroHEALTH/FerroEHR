// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The children of a constrained attribute against the objects the template has there.
//!
//! An attribute with objects takes no other (AOM 1.4 `c_attribute.adoc`, `any_allowed`).
//! Where only the name tells the objects of one id apart (BASE `master11-paths.adoc`
//! §"Using a Name-based Predicate"), a child under another name conforms to none of them.

use super::Validator;
use super::compiled::{ClosedPlan, Id, mark};
use super::siblings::own_term;
use super::subtype;
use crate::flat::instance::Instance;
use crate::flat::webtemplate::constraint::{
    FixedName, WebTemplateClosedAttribute, WebTemplateSharedId,
};
use crate::rm_instance::ValidationKind;

/// The objects of one id in a container that each have a name the template fixes.
#[derive(Debug, Clone)]
pub(super) struct Told {
    id: Id,
    names: Vec<FixedName>,
}

impl Told {
    /// Those of `closed`, whose objects of one container and id are in `shared`.
    pub(super) fn of(
        closed: &WebTemplateClosedAttribute,
        shared: &[WebTemplateSharedId],
    ) -> Vec<Self> {
        let told = closed.told_by_name(shared).into_iter();
        told.map(|(id, names)| Self {
            id: Id::new(&id),
            names,
        })
        .collect()
    }

    /// Whether these are the objects of `id`, whose mark is `mark`.
    fn are(&self, id: &str, mark: u64) -> bool {
        self.id.is(Some(id), mark)
    }

    /// Whether `node` has the name of one of them.
    fn name<'i, I: Instance<'i>>(&self, node: I) -> bool {
        let text = node.attr("name").and_then(|name| name.str_at("value"));
        let code = own_term(node);
        self.names.iter().any(|name| {
            text == Some(&*name.text) || code.is_some_and(|code| name.code.as_deref() == Some(code))
        })
    }
}

impl Validator {
    /// Matches every child under one closed attribute against its sibling
    /// alternatives and slots, and returns the per-slot filler counts.
    #[expect(
        clippy::indexing_slicing,
        reason = "`counts` is sized `ca.slots.len()` and the index is a `position` over those same slots, so it is in bounds by construction"
    )]
    pub(super) fn match_closed_children<'i, I: Instance<'i>>(
        &mut self,
        container: I,
        ca: &WebTemplateClosedAttribute,
        closed: &ClosedPlan,
    ) -> Vec<usize> {
        let attribute = &*closed.attribute;
        let mut counts = vec![0usize; ca.slots.len()];
        for child in container.objects(attribute) {
            let Some(nid) = child.str_at("archetype_node_id").filter(|s| !s.is_empty()) else {
                continue;
            };
            let ct = child.rm_type().unwrap_or("");
            let marked = mark(nid);
            let id_types = || {
                closed
                    .allowed
                    .iter()
                    .zip(&ca.allowed_rm_types)
                    .filter(move |(a, _)| a.is(Some(nid), marked))
                    .map(|(_, t)| t.as_str())
            };
            if id_types().next().is_some() {
                // NOTE: AOM 1.4 `c_object.adoc` `rm_type_name`, "Reference model type that this
                // node corresponds to": a child the id matches must conform to that type too.
                if !ct.is_empty() && !id_types().any(|t| subtype::conforms(ct, t)) {
                    self.push(
                        &ca.path,
                        format!(
                            "node '{nid}' under '{attribute}' is a {ct}, which conforms to \
                             none of the RM types the template allows there [{}]",
                            id_types().collect::<Vec<_>>().join(", ")
                        ),
                        ValidationKind::WrongType,
                    );
                }
                let mut told = closed.told.iter();
                if let Some(told) = told.find(|told| told.are(nid, marked) && !told.name(child)) {
                    let names = told.names.iter().map(|name| format!("'{}'", name.text));
                    self.push(
                        &ca.path,
                        format!(
                            "node '{nid}' under '{attribute}' has a name the template gives \
                             none of the nodes of that id: {}",
                            names.collect::<Vec<_>>().join(", ")
                        ),
                        ValidationKind::Unexpected,
                    );
                }
                continue; // Matches a fixed sibling alternative.
            }
            match ca.slots.iter().position(|s| s.admits(ct, nid)) {
                Some(i) => counts[i] += 1,
                None => self.push(
                    &ca.path,
                    format!(
                        "unexpected node '{nid}' under '{attribute}': no matching archetype \
                         constraint or slot"
                    ),
                    ValidationKind::Unexpected,
                ),
            }
        }
        counts
    }
}
