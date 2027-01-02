// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The names of an example whose template closes the list of them.
//!
//! A node is built under the rubric of its archetype, which need not be one of the several
//! names a list gives it. An example invents its values, so it takes one of those.

use std::collections::BTreeSet;

use openehr_rm::v1_2::access::RmObject;
use openehr_rm::v1_2::paths::RmPath;

use super::for_each_in_tree;
use crate::flat::error::FlatError;
use crate::flat::room::Room;
use crate::flat::typed::{self, Build as _};
use crate::flat::validation::closure::is_named;
use crate::flat::webtemplate::constraint::{ClosedNames, FixedName, OWN_TERMS};
use crate::flat::webtemplate::model::WebTemplateNode;

/// Gives each node below `node` whose name is outside its closed list a name of the list,
/// and the root of the template too. What is copied is taken from `room`.
///
/// # Errors
/// [`FlatError::TooLarge`] when `room` has no place for it.
pub(super) fn keep_to_lists(
    composition: &mut dyn RmObject,
    node: &WebTemplateNode,
    room: &Room,
) -> Result<(), FlatError> {
    if let Some(first) = node.root_names.first()
        && !is_named(&node.root_names, typed::view(&*composition))
    {
        rename(composition, first, room)?;
    }
    for list in &node.closed_names {
        // NOTE: no openEHR spec governs example generation: a path that does not parse
        // locates nothing, so nothing is renamed.
        let Ok(path) = list.attribute.parse::<RmPath>() else {
            continue;
        };
        let Some((last, owner)) = path.segments.split_last() else {
            continue;
        };
        for_each_in_tree(composition, owner, &mut |holder| {
            keep_to_list(holder, &last.attribute, list, room)
        })?;
    }
    for child in &node.children {
        keep_to_lists(composition, child, room)?;
    }
    Ok(())
}

/// Renames the nodes of `list` under `attribute` of `holder`, each to a name no other of them
/// has while the list has one, and to the first name after that.
fn keep_to_list(
    holder: &mut dyn RmObject,
    attribute: &str,
    list: &ClosedNames,
    room: &Room,
) -> Result<(), FlatError> {
    let of_list =
        |node: &dyn RmObject| typed::str_at(node, &["archetype_node_id"]) == Some(list.id.as_str());
    let held: BTreeSet<String> = holder
        .items(attribute)
        .into_iter()
        .flatten()
        .filter(|node| of_list(*node))
        .filter_map(|node| typed::str_at(node, &["name", "value"]).map(str::to_owned))
        .collect();
    let mut left = list.names.iter().filter(|name| !held.contains(&name.text));
    let mut keep = |node: &mut dyn RmObject| {
        if !of_list(&*node) || is_named(&list.names, typed::view(&*node)) {
            return Ok(());
        }
        match left.next().or(list.names.first()) {
            Some(name) => rename(node, name, room),
            None => Ok(()),
        }
    };
    if let Some(node) = holder.object_mut(attribute) {
        return keep(node);
    }
    for node in holder.items_mut(attribute).into_iter().flatten() {
        keep(node)?;
    }
    Ok(())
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
