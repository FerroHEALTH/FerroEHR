// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The marks that tell the nodes of a stored object apart.
//!
//! A mark is a uid of its own in the copy a form reads, so a node the form
//! writes back names the stored node it is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Takes the elements of the marks `cleared` out of the lists of `tree`, with
/// each cluster that is left without items.
pub(super) fn take_out(tree: &mut Value, cleared: &BTreeSet<String>) {
    let class_is =
        |entry: &Value, class: &str| entry.get("_type").and_then(Value::as_str) == Some(class);
    match tree {
        Value::Object(members) => {
            let mut emptied = Vec::new();
            for (name, below) in members.iter_mut() {
                let held = below.as_array().is_some_and(|entries| !entries.is_empty());
                take_out(below, cleared);
                if held && below.as_array().is_some_and(Vec::is_empty) {
                    emptied.push(name.clone());
                }
            }
            for name in emptied {
                members.remove(&name);
            }
        }
        Value::Array(entries) => {
            for entry in entries.iter_mut() {
                take_out(entry, cleared);
            }
            entries.retain(|entry| {
                let taken = class_is(entry, "ELEMENT")
                    && mark_of(entry).is_some_and(|mark| cleared.contains(mark));
                let empty = class_is(entry, "CLUSTER") && entry.get("items").is_none();
                !taken && !empty
            });
        }
        _ => {}
    }
}

/// The attribute a mark stands in (RM `LOCATABLE.uid`).
pub(super) const UID: &str = "uid";

/// Calls `visit` with the members of every object below `tree`, the root
/// left out.
pub(super) fn for_members(tree: &mut Value, visit: &mut impl FnMut(&mut Map<String, Value>)) {
    let below: Vec<&mut Value> = match tree {
        Value::Object(members) => members.values_mut().collect(),
        Value::Array(entries) => entries.iter_mut().collect(),
        _ => return,
    };
    for value in below {
        if let Value::Object(members) = value {
            visit(members);
        }
        for_members(value, visit);
    }
}

/// Calls `visit` with every value of `tree`, a value before those below it.
pub(super) fn for_nodes<'v>(tree: &'v Value, visit: &mut impl FnMut(&'v Value)) {
    visit(tree);
    match tree {
        Value::Object(members) => members.values().for_each(|below| for_nodes(below, visit)),
        Value::Array(entries) => entries.iter().for_each(|below| for_nodes(below, visit)),
        _ => {}
    }
}

/// Gives `node`, when it is an archetype node, a mark no other node has, and
/// keeps the uid it had in `uids`.
pub(super) fn mark(node: &mut Map<String, Value>, uids: &mut BTreeMap<String, Option<Value>>) {
    if !node.contains_key("archetype_node_id") {
        return;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "a mark is random and keys no row: it lives for one request"
    )]
    let mark = Uuid::new_v4().to_string();
    let had = node.insert(
        String::from(UID),
        json!({"_type": "HIER_OBJECT_ID", "value": mark}),
    );
    uids.insert(mark, had);
}

pub(super) fn mark_of_members(members: &Map<String, Value>) -> Option<&str> {
    members.get(UID)?.get("value")?.as_str()
}

/// The mark of the node `value`, when it carries one.
pub(super) fn mark_of(value: &Value) -> Option<&str> {
    mark_of_members(value.as_object()?)
}

/// Adds to `marks` the mark of `value` and of every node below it.
pub(super) fn marks_in<'v>(value: &'v Value, marks: &mut BTreeSet<&'v str>) {
    for_nodes(value, &mut |node| marks.extend(mark_of(node)));
}

/// The entries of `held` by the marks in them.
pub(super) struct Marked<'v>(Vec<BTreeSet<&'v str>>);

impl<'v> Marked<'v> {
    pub(super) fn of(held: &'v [Value]) -> Self {
        Self(
            held.iter()
                .map(|entry| {
                    let mut marks = BTreeSet::new();
                    marks_in(entry, &mut marks);
                    marks
                })
                .collect(),
        )
    }

    /// The index of the held entry `entry` is: the one that holds its mark,
    /// or the marks of the nodes below it when the form writes the entry
    /// itself without one. `None` when no mark says so, or two entries do.
    pub(super) fn slot(&self, entry: &Value) -> Option<usize> {
        let own = mark_of(entry);
        let mut marks = BTreeSet::new();
        marks_in(entry, &mut marks);
        let mut slots = self.0.iter().enumerate().filter(|(_, held)| match own {
            Some(own) => held.contains(own),
            None => !held.is_disjoint(&marks),
        });
        let (slot, _) = slots.next()?;
        slots.next().is_none().then_some(slot)
    }
}
