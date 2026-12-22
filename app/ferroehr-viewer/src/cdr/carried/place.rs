// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The changes of a form put into the places of the stored object.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::cdr::carried::Unplaced;
use crate::cdr::carried::marks::{Marked, mark_of};

/// Whether the person's changes go into the object `value` is, rather than
/// replace it: an archetype node, and the two classes that hold data values
/// without being one.
pub(super) fn holds_values(value: &Value) -> bool {
    value.get("archetype_node_id").is_some()
        || matches!(
            value.get("_type").and_then(Value::as_str),
            Some("EVENT_CONTEXT" | "ISM_TRANSITION")
        )
}

/// Whether `one` and `other` are written as one template node of one class.
pub(super) fn is_same_node(one: &Value, other: &Value) -> bool {
    let same = |name: &str| one.get(name) == other.get(name);
    holds_values(one) && same("_type") && same("archetype_node_id")
}

/// `node` without the entries of its lists.
pub(super) fn without_lists(node: &Value) -> Value {
    let mut node = node.clone();
    if let Value::Object(members) = &mut node {
        members.retain(|_, value| !value.is_array());
    }
    node
}

/// The entries of `list`, none for an absent one; `None` for no list.
pub(super) fn entries(list: Option<&Value>) -> Option<&[Value]> {
    match list {
        None => Some(&[]),
        Some(Value::Array(entries)) => Some(entries),
        Some(_) => None,
    }
}

/// Whether `entry` is an event or an activity, which FLAT writes without a
/// uid (Simplified Formats `master05`), so an empty one carries no mark.
pub(super) fn takes_no_mark(entry: &Value) -> bool {
    matches!(
        entry.get("_type").and_then(Value::as_str),
        Some("POINT_EVENT" | "INTERVAL_EVENT" | "ACTIVITY")
    )
}

/// Whether `one` and `other` are of one template node, and of one time when
/// `timed` asks it.
pub(super) fn alike(one: &Value, other: &Value, timed: bool) -> bool {
    let same = |at: &str| one.pointer(at) == other.pointer(at);
    same("/_type") && same("/archetype_node_id") && (!timed || same("/time/value"))
}

/// The held entry an event or an activity without a mark is: the only one of
/// its node, or of its node and time, in each of the `lists` of entries no
/// mark names, the first of them the held one. The form takes out no such
/// entry, so the one it wrote before is the one it writes after. `None` when
/// more of them are alike.
pub(super) fn only_one_like(entry: &Value, lists: [&[(usize, &Value)]; 3]) -> Option<usize> {
    if !takes_no_mark(entry) {
        return None;
    }
    [false, true].into_iter().find_map(|timed| {
        let mut slots = lists.into_iter().map(|list| {
            let mut among = list.iter().filter(|(_, other)| alike(entry, other, timed));
            let (slot, _) = among.next()?;
            among.next().is_none().then_some(*slot)
        });
        let held = slots.next()??;
        slots.all(|slot| slot.is_some()).then_some(held)
    })
}

/// Where in the stored object the comparison stands.
#[derive(Clone, Default)]
pub(super) struct Place {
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
    pub(super) fn carried(
        &self,
        stored: &Value,
        shown: &Value,
        wanted: &Value,
    ) -> Result<Value, Unplaced> {
        if shown == wanted {
            return Ok(stored.clone());
        }
        let one_node = [shown, wanted]
            .into_iter()
            .all(|other| is_same_node(stored, other))
            && mark_of(shown) == mark_of(wanted);
        match (stored, shown, wanted) {
            (Value::Object(held), Value::Object(from), Value::Object(to)) if one_node => {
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
                    // A structure the object holds without anything the form shows, such as an empty tree.
                    (Some(kept), None, Some(after)) if is_same_node(kept, after) => {
                        Some(place.carried(kept, &without_lists(after), after)?)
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

    /// The entries of `held` with what `to` changes of `from`.
    ///
    /// They stay in the order of `held`, since a form writes them in an order
    /// of its own, FLAT in the template's. Only entries that `to` has in
    /// another order than `from` take the order of `to`. An entry the form
    /// does not show stays behind the shown entry it stood behind, or behind
    /// the one before that when it is gone, and a new one stands behind the
    /// entry `to` has before it.
    fn list<'v>(
        &self,
        held: &'v [Value],
        from: &'v [Value],
        to: &'v [Value],
    ) -> Result<Vec<Value>, Unplaced> {
        let marked = Marked::of(held);
        let named: BTreeSet<usize> = [from, to]
            .into_iter()
            .flatten()
            .filter_map(|entry| marked.slot(entry))
            .collect();
        let unnamed = |list: &'v [Value]| -> Vec<(usize, &'v Value)> {
            let entries = list.iter().enumerate();
            entries
                .filter(|(_, entry)| marked.slot(entry).is_none())
                .collect()
        };
        let mut held_unnamed: Vec<(usize, &Value)> = held.iter().enumerate().collect();
        held_unnamed.retain(|(slot, _)| !named.contains(slot));
        let (from_unnamed, to_unnamed) = (unnamed(from), unnamed(to));
        let slot_of = |entry: &Value| {
            marked
                .slot(entry)
                .or_else(|| only_one_like(entry, [&held_unnamed, &from_unnamed, &to_unnamed]))
        };
        // An entry the form writes without a mark is known to be untouched, or not known at all.
        let unknown = |list: &[Value]| -> Vec<Value> {
            list.iter()
                .filter(|entry| slot_of(entry).is_none())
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
            if let Some(slot) = slot_of(entry)
                && shown.insert(slot, entry).is_some()
            {
                return Err(self.unplaced());
            }
        }
        let mut wanted: BTreeSet<usize> = BTreeSet::new();
        for slot in to.iter().filter_map(&slot_of) {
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
        let order_of = |list: &[Value]| -> Vec<usize> {
            let slots = list.iter().filter_map(&slot_of);
            slots.filter(|slot| wanted.contains(slot)).collect()
        };
        let mut order = order_of(to);
        if order == order_of(from) {
            order.sort_unstable();
        }
        // The wanted entries by their slot, and the new ones by the slot they stand behind.
        let mut changed: BTreeMap<usize, Value> = BTreeMap::new();
        let mut new: BTreeMap<Option<usize>, Vec<Value>> = BTreeMap::new();
        let mut last = None;
        for entry in to {
            let slot = slot_of(entry);
            match slot.and_then(|slot| Some((slot, held.get(slot)?, shown.get(&slot)?))) {
                Some((slot, kept, before)) => {
                    changed.insert(slot, self.carried(kept, before, entry)?);
                    last = Some(slot);
                }
                // Untouched and nameless: its stored self is among the hidden ones.
                None if untouched => {}
                None => new.entry(last).or_default().push(entry.clone()),
            }
        }
        let mut next = Vec::new();
        for slot in std::iter::once(None).chain(order.into_iter().map(Some)) {
            next.extend(slot.and_then(|slot| changed.remove(&slot)));
            next.extend(new.remove(&slot).unwrap_or_default());
            let hidden = behind.remove(&slot).unwrap_or_default();
            next.extend(hidden.into_iter().cloned());
        }
        Ok(next)
    }
}
