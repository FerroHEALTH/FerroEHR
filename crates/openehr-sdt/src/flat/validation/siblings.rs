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

use openehr_rm::v1_2::paths::PathSegment;

use super::compiled::Selector;
use crate::flat::instance::{Instance, at};
use crate::flat::rmpath;
use crate::flat::room::Room;
use crate::flat::webtemplate::constraint::{OWN_TERMS, Place, WebTemplateClosedAttribute};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The objects of one container at one path relative to the Web Template node.
pub(super) struct Shared {
    pub(super) path: Vec<PathSegment>,
    bounds: (i32, i32),
    /// Whether they are several.
    several: bool,
    place: Place,
    /// The term of the archetype itself the template names them by.
    code: Option<String>,
}

/// The objects below `node` that share their container and their id, those the
/// Web Template has no node for among them.
pub(super) fn shared(node: &WebTemplateNode) -> Vec<Shared> {
    let own = node.aql_path.as_str();
    let relative = |path: &str| path.strip_prefix(own).map_or_default(rmpath::parse);
    node.shared_ids
        .iter()
        .map(|object| Shared {
            path: relative(&object.path),
            bounds: object.occurrences,
            several: object.several,
            place: object.place,
            code: object.name.as_ref().and_then(|name| name.code.clone()),
        })
        .collect()
}

/// The terms of the archetype itself that a template names siblings of one id by.
///
/// A name with the text of a sibling is that sibling's, whatever its code. Another that
/// states one of the terms is judged by the code: its words may be those of another
/// language (RM common `master03-archetyped_package.adoc` §"The `LOCATABLE` class").
#[derive(Debug, Clone, Default)]
pub(super) struct Terms {
    /// The one of the object asked for, where it is named by one.
    own: Option<String>,
    all: Vec<String>,
    /// The names of all of them.
    texts: Vec<String>,
}

impl Terms {
    /// Whether `node` states the term of the object asked for; `None` where its name
    /// states none of the terms, or has the text of one of them.
    pub(super) fn names<'i, I: Instance<'i>>(&self, node: I) -> Option<bool> {
        let code = own_term(node)?;
        let stated = self.all.iter().any(|term| term == code);
        let text = node.attr("name").and_then(|name| name.str_at("value"));
        if !stated || self.texts.iter().any(|own| Some(own.as_str()) == text) {
            return None;
        }
        Some(self.own.as_deref() == Some(code))
    }
}

/// The code of the archetype's own term the name of `node` states.
pub(super) fn own_term<'i, I: Instance<'i>>(node: I) -> Option<&'i str> {
    let code = at(node, &["name", "defining_code"])?;
    let terminology = at(code, &["terminology_id"])?.str_at("value")?;
    (terminology == OWN_TERMS)
        .then(|| code.str_at("code_string"))
        .flatten()
}

/// The siblings of one Web Template node's constraint paths.
pub(crate) struct Siblings<'a> {
    /// Every path of the node, each relative to it.
    pub(super) paths: Vec<&'a [PathSegment]>,
    pub(super) shared: &'a [Shared],
    /// The closed attributes, each with its relative path.
    pub(super) closed: Vec<(&'a WebTemplateClosedAttribute, &'a [PathSegment])>,
    /// What the names that siblings repeat are taken from.
    pub(super) room: &'a Room,
}

impl Siblings<'_> {
    /// The names the siblings of `seg` in the container `before` carry, `seg`
    /// its own among them; `None` when no other one shares its id, or when
    /// their names do not differ.
    fn names(&self, before: &[PathSegment], seg: &PathSegment) -> Option<Vec<&String>> {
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
        (names.len() > 1).then(|| names.into_iter().flatten().collect())
    }

    /// Whether an open slot beside `seg` in the container `before` takes an
    /// instance of its archetype too.
    fn slot_takes(&self, before: &[PathSegment], seg: &PathSegment) -> bool {
        let Some(id) = seg.predicate.archetype_node_id.as_deref() else {
            return false;
        };
        self.closed.iter().any(|(closed, path)| {
            path.split_last().is_some_and(|(last, container)| {
                container == before && last.attribute == seg.attribute
            }) && closed.slot_takes(id)
        })
    }

    /// The selector of the nodes `seg` constrains in the container `before`.
    ///
    /// Among siblings of one id told apart by name, a named one takes its name
    /// and the unnamed one the rest. Without one, `seg` takes every node under
    /// its id, whatever the name, but where a slot may hold the other.
    pub(super) fn identity(&self, before: &[PathSegment], seg: &PathSegment) -> Selector {
        let selector = match self.names(before, seg) {
            Some(_) if seg.predicate.name_value.is_some() => {
                Selector::with_fallback(seg, false, Vec::new())
            }
            Some(claimed) => {
                let fits = |name: &&String| self.room.take(size_of::<String>() + name.len());
                let claimed = claimed.into_iter().filter(fits).cloned().collect();
                Selector::with_fallback(seg, false, claimed)
            }
            None if self.slot_takes(before, seg) => Selector::with_fallback(seg, true, Vec::new()),
            None => {
                let mut own = seg.clone();
                own.predicate.name_value = None;
                Selector::with_fallback(&own, false, Vec::new())
            }
        };
        selector.told_by(self.terms(before, seg))
    }

    /// The archetype's own terms the template names `seg` and its siblings in the
    /// container `before` by; `None` when it names none of them so.
    pub(super) fn terms(&self, before: &[PathSegment], seg: &PathSegment) -> Option<Terms> {
        self.shared.iter().find(|object| object.code.is_some())?;
        let mut terms = Terms::default();
        for object in self.shared {
            let Some((last, container)) = object.path.split_last() else {
                continue;
            };
            let (own, of) = (&seg.predicate, &last.predicate);
            if container != before
                || last.attribute != seg.attribute
                || of.archetype_node_id != own.archetype_node_id
            {
                continue;
            }
            let repeated = [&of.name_value, &object.code].into_iter().flatten();
            let length = repeated.map(|text| 2 * size_of::<String>() + text.len());
            if !self.room.take(length.sum()) {
                return None;
            }
            terms.texts.extend(of.name_value.clone());
            if let Some(code) = &object.code {
                if of.name_value == own.name_value {
                    terms.own = Some(code.clone());
                }
                terms.all.push(code.clone());
            }
        }
        (!terms.all.is_empty()).then_some(terms)
    }

    /// The least and most nodes a container holds of the objects at `path`; `None`
    /// when no container has several there and none of them is an alternative. No
    /// alternative has to be there: `existence` says whether one of them has.
    ///
    /// Two events folded away under one path leave a container each, which no path
    /// tells apart, so the loosest bounds hold.
    pub(super) fn bounds(&self, path: &[PathSegment]) -> Option<(i32, i32)> {
        let here = || self.shared.iter().filter(|object| object.path == path);
        let alternative = here().any(|object| object.place == Place::Alternative);
        if !alternative && !here().any(|object| object.several) {
            return None;
        }
        let (least, most) = here().map(|object| object.bounds).reduce(
            |(least, most), (other_least, other_most)| {
                let unlimited = most == -1 || other_most == -1;
                let most = if unlimited { -1 } else { most.max(other_most) };
                (least.min(other_least), most)
            },
        )?;
        Some((if alternative { 0 } else { least }, most))
    }
}
