// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The names of an example whose template closes the list of them.
//!
//! A node is built under the rubric of its archetype, which need not be one of the several
//! names a list gives it. An example invents its values, so it takes one of those.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use openehr_rm::v1_2::access::RmObject;
use openehr_rm::v1_2::paths::{PathSegment, RmPath};

use super::for_each_in_tree;
use crate::flat::error::FlatError;
use crate::flat::room::Room;
use crate::flat::typed::{self, Build as _};
use crate::flat::validation::closure::is_named;
use crate::flat::webtemplate::constraint::{ClosedNames, FixedName, OWN_TERMS};
use crate::flat::webtemplate::model::WebTemplateNode;

type Place = (usize, &'static str);

/// A closed list and where its nodes stand.
struct List<'a> {
    owner: Vec<PathSegment>,
    attribute: String,
    of: &'a ClosedNames,
}

impl List<'_> {
    fn is_of(&self, node: &dyn RmObject) -> bool {
        typed::str_at(node, &["archetype_node_id"]) == Some(self.of.id.as_str())
    }
}

/// Gives each node of `composition` whose name is outside its closed list a name of the list,
/// and the root of the template `top` too. What is copied is taken from `room`.
///
/// # Errors
/// [`FlatError::TooLarge`] when `room` has no place for it.
pub(super) fn keep_to_lists(
    composition: &mut dyn RmObject,
    top: &WebTemplateNode,
    room: &Room,
) -> Result<(), FlatError> {
    if let Some(first) = top.root_names.first()
        && !is_named(&top.root_names, typed::view(&*composition))
    {
        rename(composition, first, room)?;
    }
    let mut lists = Vec::new();
    collect(top, &mut lists);
    // The path of a parent without a name leads to its named siblings too. So a node that one
    // list takes is left alone, and the path with the most names goes first.
    lists.sort_by_key(|list| {
        let named = |step: &&PathSegment| step.predicate.name_value.is_some();
        Reverse(list.owner.iter().filter(named).count())
    });
    let mut named = BTreeSet::new();
    for list in &lists {
        for_each_in_tree(composition, &list.owner, &mut |holder| {
            each(holder, &list.attribute, &mut |node| {
                if list.is_of(&*node) && is_named(&list.of.names, typed::view(&*node)) {
                    named.insert(place(&*node));
                }
                Ok(())
            })
        })?;
    }
    for list in &lists {
        for_each_in_tree(composition, &list.owner, &mut |holder| {
            keep_to_list(holder, list, &mut named, room)
        })?;
    }
    Ok(())
}

fn collect<'a>(node: &'a WebTemplateNode, lists: &mut Vec<List<'a>>) {
    for of in &node.closed_names {
        // NOTE: no openEHR spec governs example generation: a path that does not parse
        // locates nothing, so nothing is renamed.
        let Ok(path) = of.attribute.parse::<RmPath>() else {
            continue;
        };
        let mut owner = path.segments;
        if let Some(last) = owner.pop() {
            let attribute = last.attribute;
            lists.push(List {
                owner,
                attribute,
                of,
            });
        }
    }
    for child in &node.children {
        collect(child, lists);
    }
}

/// Renames the nodes of `list` in `holder` that are not among the `named`, each to a name no
/// other of them has while the list has one, and to the first name after that.
fn keep_to_list(
    holder: &mut dyn RmObject,
    list: &List<'_>,
    named: &mut BTreeSet<Place>,
    room: &Room,
) -> Result<(), FlatError> {
    let mut held = BTreeSet::new();
    each(holder, &list.attribute, &mut |node| {
        if list.is_of(&*node) {
            held.extend(typed::str_at(&*node, &["name", "value"]).map(str::to_owned));
        }
        Ok(())
    })?;
    let allowed = &list.of.names;
    let mut left = allowed.iter().filter(|name| !held.contains(&name.text));
    each(holder, &list.attribute, &mut |node| {
        if !list.is_of(&*node) || !named.insert(place(&*node)) {
            return Ok(());
        }
        match left.next().or(allowed.first()) {
            Some(name) => rename(node, name, room),
            None => Ok(()),
        }
    })
}

/// Applies `f` to each object of `attribute` in `holder`.
fn each(
    holder: &mut dyn RmObject,
    attribute: &str,
    f: &mut dyn FnMut(&mut dyn RmObject) -> Result<(), FlatError>,
) -> Result<(), FlatError> {
    if let Some(node) = holder.object_mut(attribute) {
        return f(node);
    }
    for node in holder.items_mut(attribute).into_iter().flatten() {
        f(node)?;
    }
    Ok(())
}

/// Which object `node` is: where it stands in memory, which no renaming changes, and its
/// class, as an object and its first attribute may begin at one place.
fn place(node: &dyn RmObject) -> Place {
    (std::ptr::from_ref(node).cast::<()>().addr(), node.rm_type())
}

/// Names `node` by `name`, coded where the list goes with a term of the archetype.
fn rename(node: &mut dyn RmObject, name: &FixedName, room: &Room) -> Result<(), FlatError> {
    room.fit(name.text.len() + name.code.as_ref().map_or(0, String::len))?;
    let value = match &name.code {
        Some(code) => typed::dv_coded_text(&name.text, OWN_TERMS, code)?,
        None => typed::dv_text(&name.text)?,
    };
    node.put("name", typed::o(value))
}
