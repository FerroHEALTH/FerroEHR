// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The content of a composition its Web Template has no place for.
//!
//! The flattener follows the template's paths, so what stands beside them is
//! never visited: the filler of an open `ARCHETYPE_SLOT`, a node under a name
//! its siblings tell apart, a value of a type the template does not offer. Each
//! walk records what it reached ([`Reached`]), and [`Reached::left_out`] names
//! the rest.
//!
//! NOTE: no openEHR spec governs content without a simplified path: our own design refuses the read.

use std::collections::HashMap;

use openehr_rm::v1_2::model::is_a;

use crate::flat::instance::Instance;

/// The objects a walk visited, by address and class: an object and its first
/// field may share an address, never a class.
#[derive(Debug, Default)]
pub(crate) struct Reached<'a>(HashMap<(usize, &'a str), Extent>);

/// How much of a reached object the simplified tree carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    /// The object itself; what stands below it is reached on its own.
    Node,
    /// The object with everything below it.
    Whole,
}

impl<'a> Reached<'a> {
    /// Records that the walk emitted `rm` to `extent`.
    pub(crate) fn mark<I: Instance<'a>>(&mut self, rm: I, extent: Extent) {
        if let Some(key) = rm.identity() {
            self.0.insert(key, extent);
        }
    }

    fn extent<I: Instance<'a>>(&self, rm: I) -> Option<Extent> {
        self.0.get(&rm.identity()?).copied()
    }

    /// The RM path of the first content below `rm` the walk never reached, by
    /// attribute name.
    pub(crate) fn left_out<I: Instance<'a>>(&self, rm: I) -> Option<String> {
        let mut names = rm.keys();
        names.sort_unstable();
        names.into_iter().find_map(|name| {
            let many = rm.members(name).is_some();
            rm.objects(name)
                .into_iter()
                .enumerate()
                .find_map(|(index, object)| {
                    let below = self.missing(object)?;
                    let place = if many {
                        format!("/{name}[{}]", index + 1)
                    } else {
                        format!("/{name}")
                    };
                    Some(place + &below)
                })
        })
    }

    /// Where `object` or what it holds was not reached: an empty path for the
    /// object itself.
    fn missing<I: Instance<'a>>(&self, object: I) -> Option<String> {
        // A canonical-JSON object may leave its class to the attribute's type.
        let Some(class) = object.rm_type() else {
            return self.left_out(object);
        };
        let extent = self.extent(object);
        if extent == Some(Extent::Whole) {
            return None;
        }
        if class == "ELEMENT" {
            // A value answers for its ELEMENT; without one, the ELEMENT does.
            return match object.attr("value") {
                Some(value) => self.extent(value).is_none().then(|| "/value".to_owned()),
                None => extent.is_none().then(String::new),
            };
        }
        if extent.is_none() && (class == "ACTIVITY" || is_a(class, "ENTRY")) {
            return Some(String::new());
        }
        holds_elements(class)
            .then(|| self.left_out(object))
            .flatten()
    }
}

/// Whether an object of `class` can hold an `ELEMENT` below it: every
/// `PATHABLE`, and the audit details of a feeder system.
fn holds_elements(class: &str) -> bool {
    matches!(class, "FEEDER_AUDIT" | "FEEDER_AUDIT_DETAILS") || is_a(class, "PATHABLE")
}
