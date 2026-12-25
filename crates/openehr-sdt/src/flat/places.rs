// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! One value for one place: what a build filled, so that a second value for
//! the same single-valued attribute refuses the document.
//!
//! Two field identifiers can lead to one place: the alternatives of a choice
//! `ELEMENT`, the typed and the polymorphic id of one alternative, a template
//! node and the master05 path of the attribute it constrains, and an index on a
//! node that occurs once.
//!
//! NOTE: no openEHR spec governs two values for one place: our own design refuses them, for keeping either loses the other.

use crate::flat::error::FlatError;
use crate::flat::sim::{SimChild, SimNode};
use crate::flat::webtemplate::model::WebTemplateNode;

/// How many single-valued places of a node are kept without an allocation;
/// more than a document states of any RM class but a wide template's.
const FEW: usize = 8;

/// One occurrence of a template child in a document: the child and the index
/// its path carries.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Given<'n> {
    child: &'n WebTemplateNode,
    index: Option<usize>,
}

impl<'n> Given<'n> {
    /// Occurrence `at` of `child`.
    pub(crate) fn new(child: &'n WebTemplateNode, at: usize) -> Self {
        // NOTE: Simplified Formats master04, "Instance Indexing": a node that can occur more than
        // once is indexed. A later occurrence of one that cannot still says which it is.
        let index = (child.is_repeating() || at > 0).then_some(at);
        Self { child, index }
    }

    /// Its simplified path below the node at `parent`.
    pub(crate) fn path(&self, parent: &str) -> String {
        match self.index {
            Some(index) => format!("{parent}/{}:{index}", self.child.id),
            None => format!("{parent}/{}", self.child.id),
        }
    }
}

/// The single-valued places of one node a walk filled, each by the occurrence
/// that filled it.
#[derive(Debug, Default)]
pub(crate) struct Taken<'n> {
    few: [Option<Given<'n>>; FEW],
    more: Vec<Given<'n>>,
}

impl<'n> Taken<'n> {
    /// Takes the place of `given`, whose node stands at the simplified path
    /// `parent`.
    ///
    /// # Errors
    /// [`FlatError::TwoValues`] when a value stands there, or below it.
    pub(crate) fn take(&mut self, given: Given<'n>, parent: &str) -> Result<(), FlatError> {
        let place = given.child.aql_path.as_str();
        let met = self.met(|taken| {
            taken
                .strip_prefix(place)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        if let Some(first) = met {
            return Err(two_values(first, parent, given.path(parent)));
        }
        match self.few.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => *slot = Some(given),
            None => self.more.push(given),
        }
        Ok(())
    }

    /// Refuses the value `seg` of the node `host`, at the simplified path
    /// `parent`, when the node's attribute `attr` is filled.
    ///
    /// # Errors
    /// [`FlatError::TwoValues`] naming both paths.
    pub(crate) fn refuse_attribute(
        &self,
        host: &WebTemplateNode,
        attr: &str,
        (parent, seg): (&str, &str),
    ) -> Result<(), FlatError> {
        let met = self.met(|taken| {
            taken
                .strip_prefix(host.aql_path.as_str())
                .and_then(|rest| rest.strip_prefix('/')?.strip_prefix(attr))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '[']))
        });
        met.map_or(Ok(()), |first| {
            Err(two_values(first, parent, format!("{parent}/{seg}")))
        })
    }

    /// The first occurrence whose archetype path `meets`.
    fn met(&self, meets: impl Fn(&str) -> bool) -> Option<&Given<'n>> {
        self.few
            .iter()
            .flatten()
            .chain(&self.more)
            .find(|given| meets(&given.child.aql_path))
    }
}

/// The refusal of the value at `second` beside `first`, both below `parent`.
fn two_values(first: &Given<'_>, parent: &str, second: String) -> FlatError {
    FlatError::TwoValues {
        first: first.path(parent),
        second,
        place: first.child.aql_path.clone(),
    }
}

/// What the document at `path` states for `child` of `node`: under its id, or
/// under its polymorphic one where no other child has that id.
///
/// # Errors
/// [`FlatError::TwoValues`] when it states both.
pub(crate) fn stated<'s>(
    node: &WebTemplateNode,
    child: &WebTemplateNode,
    sim: &'s SimNode,
    path: &str,
) -> Result<Option<&'s SimChild>, FlatError> {
    let given = |id: &str| {
        sim.children
            .get(id)
            .filter(|c| c.occurrences.iter().any(|occ| !occ.is_empty()))
    };
    let other = child
        .alt_json_id
        .as_deref()
        .and_then(|alt| Some((alt, given(alt)?)))
        .filter(|(alt, _)| node.children.iter().all(|c| c.id != *alt));
    match (given(&child.id), other) {
        (Some(_), Some((alt, _))) => Err(FlatError::TwoValues {
            first: format!("{path}/{}", child.id),
            second: format!("{path}/{alt}"),
            place: child.aql_path.clone(),
        }),
        (given, other) => Ok(given.or(other.map(|(_, stated)| stated))),
    }
}
