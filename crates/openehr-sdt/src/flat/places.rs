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

/// The single-valued places of one node a walk filled, each by its archetype
/// path with the simplified path that filled it.
#[derive(Debug, Default)]
pub(crate) struct Taken(Vec<(String, String)>);

impl Taken {
    /// Takes `place` for the value at the simplified path `path`.
    ///
    /// # Errors
    /// [`FlatError::TwoValues`] when a value stands there, or below it.
    pub(crate) fn take(&mut self, place: &str, path: &str) -> Result<(), FlatError> {
        self.refuse(path, |taken| {
            taken
                .strip_prefix(place)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })?;
        self.0.push((place.to_owned(), path.to_owned()));
        Ok(())
    }

    /// Refuses the value at the simplified path `path` when attribute `attr` of
    /// the node at archetype path `host` is filled.
    ///
    /// # Errors
    /// [`FlatError::TwoValues`] naming both paths.
    pub(crate) fn refuse_attribute(
        &self,
        host: &str,
        attr: &str,
        path: &str,
    ) -> Result<(), FlatError> {
        self.refuse(path, |taken| {
            taken
                .strip_prefix(host)
                .and_then(|rest| rest.strip_prefix('/')?.strip_prefix(attr))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '[']))
        })
    }

    fn refuse(&self, path: &str, meets: impl Fn(&str) -> bool) -> Result<(), FlatError> {
        match self.0.iter().find(|(place, _)| meets(place)) {
            None => Ok(()),
            Some((place, first)) => Err(FlatError::TwoValues {
                first: first.clone(),
                second: path.to_owned(),
                place: place.clone(),
            }),
        }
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
        .filter(|alt| node.children.iter().all(|c| c.id != *alt))
        .and_then(|alt| Some((alt, given(alt)?)));
    match (given(&child.id), other) {
        (Some(_), Some((alt, _))) => Err(FlatError::TwoValues {
            first: format!("{path}/{}", child.id),
            second: format!("{path}/{alt}"),
            place: child.aql_path.clone(),
        }),
        (given, other) => Ok(given.or(other.map(|(_, stated)| stated))),
    }
}
