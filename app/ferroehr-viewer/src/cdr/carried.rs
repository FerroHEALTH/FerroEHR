// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored object carried into its next version with only what a person
//! changed.
//!
//! A form shows a part of an object and writes what it shows in its own way:
//! a coded name as its text, a list without the entries it has no room for.
//! A save that sends what the form writes loses the rest, also where nobody
//! touched it. So a save compares two writings of the same form, `shown` of
//! the object as it was read and `wanted` with the person's changes, and
//! applies their difference to the stored object. An object saved untouched
//! is the object that was read.
//!
//! - **An entry of a list is known by a mark, never by its place or its
//!   likeness.** The form reads [`Stored::marked`], a copy in which each
//!   archetype node has a uid of its own, and writes the uid back with the
//!   node. An entry the person deletes goes with all it held, and a new one
//!   has no mark and starts empty. A change to a list whose entries the form
//!   writes without their marks is refused.
//! - **A data value is one whole.** A changed one is the value the form
//!   writes, and nothing said of the old value, such as its mapping, stays
//!   beside it.
//!
//! No specification governs how a client edits an object: our own design. A
//! version holds the whole object (RM common, change control), so a part a
//! client leaves out is a part it deletes.

#![expect(
    clippy::disallowed_types,
    reason = "the comparison is of canonical JSON trees of any RM class, never of one typed object"
)]

use std::collections::{BTreeMap, BTreeSet};

use openehr_its::json::{JsonParseError, from_canonical_value, to_canonical_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// A change that has no certain place in the stored object.
///
/// `Debug` names no node: a runtime name may be a person's own words.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
#[error("the change has no certain place in the stored object, at {}", path.join("/"))]
pub struct Unplaced {
    /// The attributes that lead to the place, from the object's root.
    pub path: Vec<String>,
    /// The name of the nearest named node of the stored object on the way
    /// there (RM `LOCATABLE.name`).
    pub node: Option<String>,
}

impl std::fmt::Debug for Unplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unplaced")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Why an object is not carried into its next version.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CarryError {
    /// A change has no certain place in the stored object.
    #[error(transparent)]
    Unplaced(#[from] Unplaced),
    /// The object, marked or carried, does not read as its class.
    #[error("the object does not read as its class")]
    Shape(#[source] JsonParseError),
}

/// An object as the CDR holds it, with the copy a form reads.
pub struct Stored<T> {
    /// The canonical JSON of the copy.
    tree: Value,
    /// The copy.
    marked: T,
    /// The uid each marked node had, by its mark.
    uids: BTreeMap<String, Option<Value>>,
}

impl<T> std::fmt::Debug for Stored<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("nodes", &self.uids.len())
            .finish_non_exhaustive()
    }
}

impl<T: Serialize + DeserializeOwned> Stored<T> {
    /// `object` with the copy a form reads.
    ///
    /// # Errors
    /// Returns [`CarryError::Shape`] for a class that takes no uid on its
    /// nodes, which no `LOCATABLE` is.
    pub fn of(object: &T) -> Result<Self, CarryError> {
        let mut tree = to_canonical_value(object);
        let mut uids = BTreeMap::new();
        for_members(&mut tree, &mut |node| mark(node, &mut uids));
        let marked = from_canonical_value(&tree).map_err(CarryError::Shape)?;
        Ok(Self { tree, marked, uids })
    }

    /// The copy a form reads: the object with a mark in the `uid` of every
    /// archetype node below its root.
    #[must_use]
    pub fn marked(&self) -> &T {
        &self.marked
    }

    /// The next version of the object: the object with the difference
    /// between `shown`, what the form writes of [`Self::marked`] untouched,
    /// and `wanted`, what it writes with the person's changes.
    ///
    /// With no difference the answer equals the object. `cleared` holds the
    /// marks of the elements the person took out.
    ///
    /// # Errors
    /// Returns [`CarryError::Unplaced`] for a change with no certain place in
    /// the object and for one that would take out an element that is not in
    /// `cleared`, such as one the form does not show, and [`CarryError::Shape`] when the carried object is no
    /// `T`.
    pub fn next(&self, shown: &T, wanted: &T, cleared: &BTreeSet<String>) -> Result<T, CarryError> {
        let mut next = Place::default().carried(
            &self.tree,
            &to_canonical_value(shown),
            &to_canonical_value(wanted),
        )?;
        self.keeps_elements(&next, cleared)?;
        for_members(&mut next, &mut |node| self.unmark(node));
        from_canonical_value(&next).map_err(CarryError::Shape)
    }

    /// The canonical JSON of [`Self::marked`].
    #[must_use]
    pub fn tree(&self) -> &Value {
        &self.tree
    }

    /// Refuses a `next` that lost an element the person did not clear.
    fn keeps_elements(&self, next: &Value, cleared: &BTreeSet<String>) -> Result<(), Unplaced> {
        let mut kept = BTreeSet::new();
        marks_in(next, &mut kept);
        let mut lost = None;
        for_nodes(&self.tree, &mut |node| {
            let element = node.get("_type").and_then(Value::as_str) == Some("ELEMENT");
            if let Some(mark) = mark_of(node).filter(|_| element)
                && !kept.contains(mark)
                && !cleared.contains(mark)
            {
                lost = Some(node);
            }
        });
        match lost {
            None => Ok(()),
            Some(node) => Err(Unplaced {
                path: Vec::new(),
                node: node
                    .get("name")
                    .and_then(|name| name.get("value"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }),
        }
    }

    /// Gives a marked `node` the uid it had.
    fn unmark(&self, node: &mut Map<String, Value>) {
        let had = mark_of_members(node).and_then(|mark| self.uids.get(mark));
        match had.cloned() {
            Some(Some(uid)) => {
                node.insert(String::from(UID), uid);
            }
            Some(None) => {
                node.remove(UID);
            }
            None => {}
        }
    }
}

/// The attribute a mark stands in (RM `LOCATABLE.uid`).
const UID: &str = "uid";

/// Calls `visit` with the members of every object below `tree`, the root
/// left out.
fn for_members(tree: &mut Value, visit: &mut impl FnMut(&mut Map<String, Value>)) {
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
fn for_nodes<'v>(tree: &'v Value, visit: &mut impl FnMut(&'v Value)) {
    visit(tree);
    match tree {
        Value::Object(members) => members.values().for_each(|below| for_nodes(below, visit)),
        Value::Array(entries) => entries.iter().for_each(|below| for_nodes(below, visit)),
        _ => {}
    }
}

/// Gives `node`, when it is an archetype node, a mark no other node has, and
/// keeps the uid it had in `uids`.
fn mark(node: &mut Map<String, Value>, uids: &mut BTreeMap<String, Option<Value>>) {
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

fn mark_of_members(members: &Map<String, Value>) -> Option<&str> {
    members.get(UID)?.get("value")?.as_str()
}

/// The mark of the node `value`, when it carries one.
fn mark_of(value: &Value) -> Option<&str> {
    mark_of_members(value.as_object()?)
}

/// Adds to `marks` the mark of `value` and of every node below it.
fn marks_in<'v>(value: &'v Value, marks: &mut BTreeSet<&'v str>) {
    for_nodes(value, &mut |node| marks.extend(mark_of(node)));
}

/// Whether the person's changes go into the object `value` is, rather than
/// replace it: an archetype node, and the two classes that hold data values
/// without being one.
fn holds_values(value: &Value) -> bool {
    value.get("archetype_node_id").is_some()
        || matches!(
            value.get("_type").and_then(Value::as_str),
            Some("EVENT_CONTEXT" | "ISM_TRANSITION")
        )
}

/// The entries of `list`, none for an absent one; `None` for no list.
fn entries(list: Option<&Value>) -> Option<&[Value]> {
    match list {
        None => Some(&[]),
        Some(Value::Array(entries)) => Some(entries),
        Some(_) => None,
    }
}

/// The entries of `held` by the marks in them.
struct Marked<'v>(Vec<BTreeSet<&'v str>>);

impl<'v> Marked<'v> {
    fn of(held: &'v [Value]) -> Self {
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
    fn slot(&self, entry: &Value) -> Option<usize> {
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

/// Where in the stored object the comparison stands.
#[derive(Clone, Default)]
struct Place {
    path: Vec<String>,
    node: Option<String>,
}

impl Place {
    /// The place of the attribute `name` of `held`.
    fn under(&self, held: &Map<String, Value>, name: &str) -> Self {
        let mut path = self.path.clone();
        path.push(name.to_owned());
        let named = held
            .get("name")
            .and_then(|name| name.get("value"))
            .and_then(Value::as_str);
        Self {
            path,
            node: named.map(str::to_owned).or_else(|| self.node.clone()),
        }
    }

    fn unplaced(&self) -> Unplaced {
        Unplaced {
            path: self.path.clone(),
            node: self.node.clone(),
        }
    }

    /// `stored` with what `wanted` changes of `shown`.
    fn carried(&self, stored: &Value, shown: &Value, wanted: &Value) -> Result<Value, Unplaced> {
        if shown == wanted {
            return Ok(stored.clone());
        }
        let one_node = [shown, wanted].into_iter().all(|other| {
            holds_values(other)
                && other.get("_type") == stored.get("_type")
                && other.get("archetype_node_id") == stored.get("archetype_node_id")
        }) && mark_of(shown) == mark_of(wanted);
        match (stored, shown, wanted) {
            (Value::Object(held), Value::Object(from), Value::Object(to))
                if one_node && holds_values(stored) =>
            {
                self.members(held, from, to)
            }
            // A data value, a node of another class, or a new node: the person's own.
            _ => Ok(wanted.clone()),
        }
    }

    /// The members of `held` with what `to` changes of `from`.
    fn members(
        &self,
        held: &Map<String, Value>,
        from: &Map<String, Value>,
        to: &Map<String, Value>,
    ) -> Result<Value, Unplaced> {
        let mut next = held.clone();
        let names: BTreeSet<&String> = from.keys().chain(to.keys()).collect();
        for name in names {
            let (before, after, kept) = (from.get(name), to.get(name), held.get(name));
            if before == after {
                continue;
            }
            let place = self.under(held, name);
            let changed = if [before, after].into_iter().flatten().any(Value::is_array) {
                let (Some(kept), Some(before), Some(after)) =
                    (entries(kept), entries(before), entries(after))
                else {
                    return Err(place.unplaced());
                };
                let list = place.list(kept, before, after)?;
                (!list.is_empty()).then_some(Value::Array(list))
            } else {
                match (kept, before, after) {
                    (Some(kept), Some(before), Some(after)) => {
                        Some(place.carried(kept, before, after)?)
                    }
                    // The object holds something here that the form did not show.
                    (Some(kept), None, Some(after)) if kept != after => {
                        return Err(place.unplaced());
                    }
                    (_, _, after) => after.cloned(),
                }
            };
            match changed {
                Some(changed) => next.insert(name.clone(), changed),
                None => next.remove(name),
            };
        }
        Ok(Value::Object(next))
    }

    /// The entries of `held` with what `to` changes of `from`, in the order
    /// of `to`. An entry the form does not show stays behind the shown entry
    /// it stood behind, or behind the one before that when it is gone.
    fn list(&self, held: &[Value], from: &[Value], to: &[Value]) -> Result<Vec<Value>, Unplaced> {
        let marked = Marked::of(held);
        // An entry the form writes without a mark is known to be untouched, or not known at all.
        let unknown = |list: &[Value]| -> Vec<Value> {
            list.iter()
                .filter(|entry| marked.slot(entry).is_none())
                .cloned()
                .collect()
        };
        let nameless = unknown(from);
        let untouched = !nameless.is_empty();
        if untouched && nameless != unknown(to) {
            return Err(self.unplaced());
        }
        let mut shown: BTreeMap<usize, &Value> = BTreeMap::new();
        for entry in from {
            if let Some(slot) = marked.slot(entry)
                && shown.insert(slot, entry).is_some()
            {
                return Err(self.unplaced());
            }
        }
        let mut wanted: BTreeSet<usize> = BTreeSet::new();
        for slot in to.iter().filter_map(|entry| marked.slot(entry)) {
            if !shown.contains_key(&slot) || !wanted.insert(slot) {
                return Err(self.unplaced());
            }
        }
        // The hidden entries by the wanted entry they stand behind, `None` for those before any.
        let mut behind: BTreeMap<Option<usize>, Vec<&Value>> = BTreeMap::new();
        let mut last = None;
        for (slot, entry) in held.iter().enumerate() {
            if wanted.contains(&slot) {
                last = Some(slot);
            } else if !shown.contains_key(&slot) {
                behind.entry(last).or_default().push(entry);
            }
        }
        let mut hidden = |after: Option<usize>| behind.remove(&after).unwrap_or_default();
        let mut next: Vec<Value> = hidden(None).into_iter().cloned().collect();
        for entry in to {
            let slot = marked.slot(entry);
            match slot.and_then(|slot| Some((held.get(slot)?, shown.get(&slot)?))) {
                Some((kept, before)) => next.push(self.carried(kept, before, entry)?),
                // Untouched and nameless: its stored self is among the hidden ones.
                None if untouched => {}
                None => next.push(entry.clone()),
            }
            if slot.is_some() {
                next.extend(hidden(slot).into_iter().cloned());
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `stored` carried over the difference of two writings that hold no
    /// mark.
    fn next(stored: &Value, shown: &Value, wanted: &Value) -> Result<Value, Unplaced> {
        Place::default().carried(stored, shown, wanted)
    }

    /// The next version of `stored` for a form that writes the marked copy as
    /// `writes` makes it and the person's changes as `changes` makes that.
    fn edited(
        stored: &Value,
        writes: impl Fn(&mut Value),
        changes: impl Fn(&mut Value),
    ) -> Result<Value, CarryError> {
        let held = Stored::of(stored).expect("a marked copy");
        let mut shown = held.marked().clone();
        writes(&mut shown);
        let mut wanted = shown.clone();
        changes(&mut wanted);
        let (mut before, mut after) = (BTreeSet::new(), BTreeSet::new());
        marks_in(&shown, &mut before);
        marks_in(&wanted, &mut after);
        let cleared = before.difference(&after).map(|mark| (*mark).to_owned());
        held.next(&shown, &wanted, &cleared.collect())
    }

    fn element(node: &str, name: &str, value: &str) -> Value {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": node,
            "name": {"_type": "DV_TEXT", "value": name},
            "value": {"_type": "DV_TEXT", "value": value},
        })
    }

    /// The element of the value `value` with a link the form does not show.
    fn linked(value: &str) -> Value {
        let mut element = element("at1", "Diagnosis", value);
        element["links"] = json!([{"_type": "LINK", "meaning": format!("of {value}")}]);
        element
    }

    fn tree(items: &[Value]) -> Value {
        json!({"_type": "ITEM_TREE", "archetype_node_id": "at0", "items": items})
    }

    fn cluster(items: &[Value]) -> Value {
        json!({"_type": "CLUSTER", "archetype_node_id": "at8", "items": items})
    }

    fn items(tree: &mut Value) -> &mut Vec<Value> {
        tree["items"].as_array_mut().expect("the items")
    }

    /// The form writes no link of any entry of `tree`.
    fn without_links(tree: &mut Value) {
        for item in items(tree) {
            item.as_object_mut().expect("an entry").remove("links");
        }
    }

    #[test]
    fn an_object_left_alone_is_the_stored_one_whatever_the_form_writes() {
        let mut stored = tree(&[linked("x"), linked("x"), element("at2", "Two", "y")]);
        stored["items"][2]["uid"] = json!({"_type": "HIER_OBJECT_ID", "value": "its own"});
        let next = edited(
            &stored,
            |shown| {
                without_links(shown);
                shown["items"][0]["name"] = json!({"_type": "DV_TEXT", "value": "The form's"});
                items(shown).pop();
            },
            |_| {},
        );
        assert_eq!(next.expect("carried"), stored);
    }

    #[test]
    fn a_changed_value_leaves_the_names_the_links_and_the_other_entries() {
        let stored = tree(&[linked("x"), linked("y")]);
        let next = edited(&stored, without_links, |wanted| {
            wanted["items"][1]["value"]["value"] = json!("z");
        });
        let mut expected = stored.clone();
        expected["items"][1]["value"]["value"] = json!("z");
        assert_eq!(next.expect("carried"), expected);
    }

    /// A data value is one whole: what the form does not write of the new
    /// value is not said of it.
    #[test]
    fn a_changed_value_is_replaced_whole() {
        let mut stored = tree(&[element("at1", "One", "x")]);
        stored["items"][0]["value"]["formatting"] = json!("plain");
        let next = edited(
            &stored,
            |shown| {
                let value = shown["items"][0]["value"].as_object_mut().expect("a value");
                value.remove("formatting");
            },
            |wanted| wanted["items"][0]["value"]["value"] = json!("z"),
        );
        assert_eq!(next.expect("carried"), tree(&[element("at1", "One", "z")]));
    }

    #[test]
    fn a_deleted_entry_goes_with_all_it_held_and_the_hidden_ones_stay() {
        let hidden = element("at9", "Hidden", "h");
        let stored = tree(&[linked("a"), hidden.clone(), linked("b"), linked("c")]);
        let next = edited(
            &stored,
            |shown| {
                without_links(shown);
                items(shown).remove(1);
            },
            |wanted| {
                items(wanted).remove(0);
            },
        );
        assert_eq!(
            next.expect("carried"),
            tree(&[hidden, linked("b"), linked("c")])
        );
    }

    #[test]
    fn a_new_entry_starts_empty_beside_a_deleted_one_of_its_kind() {
        let stored = tree(&[linked("asthma"), linked("eczema")]);
        let new = element("at1", "Diagnosis", "migraine");
        let next = edited(&stored, without_links, |wanted| {
            items(wanted).remove(0);
            items(wanted).push(new.clone());
        });
        assert_eq!(
            next.expect("carried"),
            tree(&[linked("eczema"), new.clone()])
        );
    }

    #[test]
    fn entries_that_change_places_keep_what_is_theirs() {
        let stored = tree(&[linked("x"), linked("y")]);
        let next = edited(&stored, without_links, |wanted| {
            items(wanted).reverse();
            wanted["items"][1]["value"]["value"] = json!("x2");
        });
        let mut changed = linked("x");
        changed["value"]["value"] = json!("x2");
        assert_eq!(next.expect("carried"), tree(&[linked("y"), changed]));
    }

    #[test]
    fn the_same_holds_inside_a_cluster() {
        let stored = tree(&[
            cluster(&[linked("a"), linked("b"), linked("c")]),
            cluster(&[linked("d")]),
        ]);
        let new = element("at1", "Diagnosis", "n");
        let next = edited(
            &stored,
            |shown| items(shown).iter_mut().for_each(without_links),
            |wanted| {
                let first = &mut wanted["items"][0];
                items(first).remove(0);
                items(first).reverse();
                items(first).push(new.clone());
            },
        );
        assert_eq!(
            next.expect("carried"),
            tree(&[
                cluster(&[linked("c"), linked("b"), new.clone()]),
                cluster(&[linked("d")]),
            ])
        );
    }

    /// The form shows a cluster without one of its elements, and the person
    /// clears the other: the cluster cannot go with the one nobody saw.
    #[test]
    fn a_node_that_holds_an_element_the_form_does_not_show_does_not_leave() {
        let mut hidden = element("at9", "Hidden", "h");
        hidden["name"]["value"] = json!("Unseen");
        let stored = tree(&[cluster(&[linked("a"), hidden]), cluster(&[linked("b")])]);
        let refused = edited(
            &stored,
            |shown| {
                items(&mut shown["items"][0]).pop();
            },
            |wanted| {
                items(wanted).remove(0);
            },
        );
        match refused {
            Err(CarryError::Unplaced(place)) => assert_eq!(place.node.as_deref(), Some("Unseen")),
            other => panic!("not refused: {other:?}"),
        }
    }

    /// The form writes the cluster without its mark, and the marks of the
    /// elements in it say which one it is.
    #[test]
    fn an_entry_written_without_its_mark_is_known_by_the_nodes_in_it() {
        let stored = tree(&[cluster(&[linked("a")]), cluster(&[linked("b")])]);
        let next = edited(
            &stored,
            |shown| {
                for item in items(shown) {
                    item.as_object_mut().expect("a cluster").remove(UID);
                    without_links(item);
                }
            },
            |wanted| wanted["items"][1]["items"][0]["value"]["value"] = json!("z"),
        );
        let mut expected = stored.clone();
        expected["items"][1]["items"][0]["value"]["value"] = json!("z");
        assert_eq!(next.expect("carried"), expected);
    }

    /// Nothing in the entries the form writes says which stored ones they
    /// are, so a change among them is refused and names the nearest node.
    #[test]
    fn a_change_among_entries_without_marks_is_refused() {
        let mut stored = tree(&[linked("x"), linked("y")]);
        stored["name"] = json!({"_type": "DV_TEXT", "value": "Tree"});
        let mut wanted = stored.clone();
        wanted["items"][0]["value"]["value"] = json!("z");
        let refused = next(&stored, &stored, &wanted).expect_err("no certain place");
        assert_eq!(refused.path, ["items"]);
        assert_eq!(refused.node.as_deref(), Some("Tree"));
        assert!(!format!("{refused:?} {refused}").contains("Tree"));
    }

    #[test]
    fn a_member_the_form_does_not_show_is_never_overwritten() {
        let stored =
            json!({"_type": "ELEMENT", "archetype_node_id": "at1", "null_reason": "hidden"});
        let shown = json!({"_type": "ELEMENT", "archetype_node_id": "at1"});
        let mut wanted = shown.clone();
        wanted["null_reason"] = json!("new");
        let refused = next(&stored, &shown, &wanted).expect_err("it would be lost unseen");
        assert_eq!(refused.path, ["null_reason"]);
    }

    /// One repeated entry is deleted and another added.
    #[test]
    fn a_new_entry_does_not_inherit_the_hidden_parts_of_a_deleted_one() {
        let coded = |value: &str, code: &str| {
            json!({"_type": "ELEMENT", "archetype_node_id": "at1", "name": {"_type": "DV_TEXT", "value": "Diagnosis"},
                "value": {"_type": "DV_CODED_TEXT", "value": value, "defining_code": {"_type": "CODE_PHRASE", "code_string": code}}})
        };
        let mut asthma = coded("Asthma", "195967001");
        asthma["value"]["mappings"] = json!([{"target": {"code_string": "J45"}}]);
        asthma["links"] = json!([{"meaning": "asthma plan"}]);
        let stored = tree(&[asthma, coded("Eczema", "43116000")]);
        let shown = tree(&[coded("Asthma", "195967001"), coded("Eczema", "43116000")]);
        let wanted = tree(&[coded("Eczema", "43116000"), coded("Migraine", "37796009")]);
        let answer = next(&stored, &shown, &wanted);
        let text = answer.map_or_else(|refused| refused.to_string(), |next| next.to_string());
        assert!(
            !text.contains("J45"),
            "the new diagnosis carries the mapping of the deleted one"
        );
    }

    /// A changed code beside the hidden mapping of the old one.
    #[test]
    fn a_changed_code_does_not_keep_the_old_mapping() {
        let value = |value: &str, code: &str| json!({"_type": "DV_CODED_TEXT", "value": value, "defining_code": {"_type": "CODE_PHRASE", "code_string": code}});
        let mut stored = value("Asthma", "195967001");
        stored["mappings"] = json!([{"target": {"code_string": "J45"}}]);
        let answer = next(
            &stored,
            &value("Asthma", "195967001"),
            &value("Migraine", "37796009"),
        );
        let text = answer.map_or_else(|refused| refused.to_string(), |next| next.to_string());
        assert!(
            !text.contains("J45"),
            "migraine keeps the mapping of asthma"
        );
    }

    /// Two repeated entries change places and text, and nothing says which is which.
    #[test]
    fn entries_without_marks_that_change_places_are_refused() {
        let mut first = element("at1", "One", "x");
        first["links"] = json!([{"meaning": "of x"}]);
        let stored = tree(&[first, element("at1", "One", "y")]);
        let shown = tree(&[element("at1", "One", "x"), element("at1", "One", "y")]);
        let wanted = tree(&[element("at1", "One", "y2"), element("at1", "One", "x2")]);
        next(&stored, &shown, &wanted).expect_err("no certain place");
    }
}
