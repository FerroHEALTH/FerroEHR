// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where in a form the CDR refused a composition.
//!
//! The CDR names each refused node by its RM path. A path that leads to one
//! field is told at that field, and any other by the names of the template's
//! nodes on its way. No specification governs this: our own design (#8761).

use std::collections::{BTreeMap, BTreeSet};

use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

use crate::cdr::faults::Fault;
use crate::views::form::{Field, Form, given, label};
use crate::views::refused_part::steps;

/// The most refused places one answer names.
const PLACES: usize = 5;

/// Where the faults of a composition stand.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Faulted {
    /// The keys of the refused fields.
    pub fields: BTreeSet<String>,
    /// The names on the way to each refused place that is no one field, `›`
    /// between them.
    pub places: Vec<String>,
}

/// The node id a predicate names, and the name it gives beside it.
fn asked(predicate: &str) -> (&str, Option<&str>) {
    let id = predicate.split([',', ' ']).next().unwrap_or_default();
    let name = predicate
        .split_once('\'')
        .map(|(_, rest)| rest.strip_suffix('\'').unwrap_or(rest));
    (id, name)
}

/// Whether the step `own` of a node of the template is the step `other` of a path.
fn is_same(own: (&str, Option<&str>), other: (&str, Option<&str>)) -> bool {
    let is_asked = match (own.1.map(asked), other.1.map(asked)) {
        (Some((id, name)), Some((other, named))) => {
            id == other && (name.is_none() || named.is_none() || name == named)
        }
        (None, None) => true,
        _ => false,
    };
    own.0 == other.0 && is_asked
}

/// Whether the node at `node` is on the way of `path`, or its end.
fn leads_to(node: &str, path: &str) -> bool {
    let (node, path) = (steps(node), steps(path));
    node.len() <= path.len()
        && node
            .into_iter()
            .zip(path)
            .all(|(own, other)| is_same(own, other))
}

/// Whether `path` names `field`: its value, what is in it, or its element.
fn is_of(field: &Field, path: &str) -> bool {
    let element = field.path.strip_suffix("/value");
    leads_to(&field.path, path)
        || element.is_some_and(|element| leads_to(element, path) && leads_to(path, element))
}

/// The names of the nodes below `node` on the way of `path`.
fn names(node: &WebTemplateNode, path: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut at = node;
    while let Some(next) = at
        .children
        .iter()
        .find(|child| leads_to(&child.aql_path, path))
    {
        names.push(label(next));
        at = next;
    }
    names
}

impl Form {
    /// Where `faults` stand in the form, posted with `values`, of the template
    /// whose nodes are below `root`.
    ///
    /// A path tells no two occurrences of a node apart, so one that leads to
    /// several filled fields is told by its names.
    #[must_use]
    pub fn faulted(
        &self,
        root: &WebTemplateNode,
        faults: &[Fault],
        values: &BTreeMap<String, Option<String>>,
    ) -> Faulted {
        let is_filled = |field: &&Field| {
            field
                .all_inputs()
                .any(|input| given(values.get(&input.key)).is_some())
        };
        let mut told = Faulted::default();
        for fault in faults {
            let of_it: Vec<&Field> = self
                .fields()
                .filter(|field| is_of(field, &fault.path))
                .collect();
            let filled: Vec<&Field> = of_it.iter().copied().filter(is_filled).collect();
            let one = match (filled.as_slice(), of_it.as_slice()) {
                ([one], _) | ([], [one]) => Some(*one),
                _ => None,
            };
            if let Some(field) = one.filter(|field| field.locked.is_none()) {
                told.fields.insert(field.key.clone());
                continue;
            }
            let place = names(root, &fault.path).join(" › ");
            if !place.is_empty() && !told.places.contains(&place) {
                told.places.push(place);
            }
        }
        told.places.truncate(PLACES);
        told
    }
}
