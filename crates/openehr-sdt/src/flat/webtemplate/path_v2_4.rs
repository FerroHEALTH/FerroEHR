// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The data path of a `v2_4` Web Template node, with the name predicate that
//! tells same-archetype siblings apart.

use std::collections::HashMap;

use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;

use super::builder_v2_4::attr_children;
use super::constraint::FixedName;
use super::interval_v2_4::cstring_under;
use super::model::WebTemplateNode;
use crate::flat::room::Room;
use crate::flat::validation::is_locatable;

/// The data path of a node below `parent`. Only a `LOCATABLE` records an
/// `archetype_node_id` (RM common master03 §LOCATABLE), so the step of any other
/// class, an `EVENT_CONTEXT` as much as a `DATA_VALUE`, takes no `[idN]`
/// predicate (ADL2 `master05-paths.adoc`; master05 §§EVENT_CONTEXT, DV_INTERVAL).
pub(super) fn build_path(
    parent: Option<&WebTemplateNode>,
    attr: Option<&str>,
    rm_type: &str,
    id: &str,
    name: Option<&str>,
) -> String {
    let (Some(parent), Some(a)) = (parent, attr) else {
        return String::new();
    };
    let path = &parent.aql_path;
    if id.is_empty() || !is_locatable(rm_type) {
        format!("{path}/{a}")
    } else if let Some(name) = name {
        format!("{path}/{a}[{id},'{name}']")
    } else {
        format!("{path}/{a}[{id}]")
    }
}

/// The single fixed name a node's `name` constraint gives it, for the
/// `[id,'Name']` predicate (BASE `master11-paths.adoc` §"Using a Name-based
/// Predicate").
pub(super) fn name_constraint(co: &CObject) -> Option<String> {
    attr_children(co, "name").find_map(|name| {
        let value = cstring_under(name, "value")?;
        match value.constraint.as_deref() {
            Some([literal]) if !literal.starts_with('/') => Some(literal.clone()),
            _ => None,
        }
    })
}

/// Every name `co` admits, or none where one of the alternatives of its `name` has no list
/// of literals (AOM2 `c_string.adoc`).
pub(super) fn closed_names(co: &CObject, room: &Room) -> Vec<FixedName> {
    let lists = attr_children(co, "name").map(|name| {
        let value = cstring_under(name, "value");
        value
            .and_then(|value| value.into_owned().constraint)
            .unwrap_or_default()
    });
    let lists: Vec<Vec<String>> = lists.collect();
    let free =
        |list: &Vec<String>| list.is_empty() || list.iter().any(|text| text.starts_with('/'));
    let texts = lists.concat();
    if lists.iter().any(free) || !room.names(&texts) {
        return Vec::new();
    }
    let names = texts.into_iter().map(|text| FixedName { text, code: None });
    names.collect()
}

/// The OPT path of an object with `node_id` under `attr_path` (ADL2
/// `master05-paths.adoc` §Overview).
pub(super) fn object_path(attr_path: &str, node_id: &str) -> String {
    if node_id.is_empty() {
        attr_path.to_owned()
    } else {
        format!("{attr_path}[{node_id}]")
    }
}

/// The attributes an operational template removed, by the OPT path of their owner.
pub(super) struct Prohibited<'a>(HashMap<&'a str, Vec<&'a str>>);

impl<'a> Prohibited<'a> {
    /// The attributes at `paths`, each the OPT path of its owner and its own name.
    pub(super) fn of(paths: &'a [String]) -> Self {
        let mut by_owner: HashMap<&str, Vec<&str>> = HashMap::new();
        for (owner, name) in paths.iter().filter_map(|path| path.rsplit_once('/')) {
            if !name.contains('[') {
                by_owner.entry(owner).or_default().push(name);
            }
        }
        Self(by_owner)
    }

    /// The names of those directly under the object at OPT path `owner`.
    pub(super) fn under(&self, owner: &str) -> &[&'a str] {
        self.0.get(owner).map_or(&[], Vec::as_slice)
    }
}
