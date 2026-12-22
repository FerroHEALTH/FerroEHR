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
//! applies their difference to the stored object. What the form does not
//! know of is not in the difference, and an object saved untouched is the
//! object that was read.
//!
//! No specification governs how a client edits an object: our own design. A
//! version holds the whole object (RM common, change control), so a part a
//! client leaves out is a part it deletes.

#![expect(
    clippy::disallowed_types,
    reason = "the comparison is of canonical JSON trees of any RM class, never of one typed object"
)]

use openehr_its::json::{from_canonical_value, to_canonical_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// A change that has no one place in the stored object, since the object and
/// the form's writing of it differ in structure there.
///
/// `Debug` names no node: a runtime name may be a person's own words.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
#[error("the change has no one place in the stored object, at {}", path.join("/"))]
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
    /// A change has no one place in the stored object.
    #[error(transparent)]
    Unplaced(#[from] Unplaced),
    /// The carried object does not read as its class.
    #[error("the carried object does not read as its class")]
    Shape(#[source] openehr_its::json::JsonParseError),
}

/// The next version of `stored`: `stored` with the difference between
/// `shown`, what the form writes of it untouched, and `wanted`, what the form
/// writes with the person's changes.
///
/// With no difference the answer equals `stored`.
///
/// # Errors
/// Returns [`CarryError::Unplaced`] for a change where `stored` has not the
/// structure `shown` has, and [`CarryError::Shape`] when the carried object
/// is no `T`.
pub fn carry<T: Serialize + DeserializeOwned>(
    stored: &T,
    shown: &T,
    wanted: &T,
) -> Result<T, CarryError> {
    let carried = Place::default().carried(
        &to_canonical_value(stored),
        &to_canonical_value(shown),
        &to_canonical_value(wanted),
    )?;
    from_canonical_value(&carried).map_err(CarryError::Shape)
}

/// Where in the stored object the comparison stands.
#[derive(Clone, Default)]
struct Place {
    path: Vec<String>,
    node: Option<String>,
}

/// What two entries of a list share when they can be one entry: the class,
/// and the node id of an archetype node (RM `LOCATABLE.archetype_node_id`).
fn kind(entry: &Value) -> (Option<&str>, Option<&str>) {
    let member = |name: &str| entry.get(name).and_then(Value::as_str);
    (member("_type"), member("archetype_node_id"))
}

/// The entries of `list`, none for an absent one; `None` for no list.
fn entries(list: Option<&Value>) -> Option<&[Value]> {
    match list {
        None => Some(&[]),
        Some(Value::Array(entries)) => Some(entries),
        Some(_) => None,
    }
}

/// The index in `to` of the entry each entry of `from` is, `None` for one
/// that has no one counterpart.
///
/// Equal entries pair first, in order. The rest pair in order within their
/// kind when both sides hold as many of it; with more on one side no pairing
/// is certain, so none is made.
fn pairs(from: &[Value], to: &[Value]) -> Vec<Option<usize>> {
    let mut paired: Vec<Option<usize>> = equal_in_order(from, to);
    let taken: Vec<usize> = paired.iter().flatten().copied().collect();
    let open_to: Vec<usize> = (0..to.len()).filter(|at| !taken.contains(at)).collect();
    let of_kind = |at: &usize, side: &[Value], wanted: &Value| {
        side.get(*at)
            .is_some_and(|entry| kind(entry) == kind(wanted))
    };
    let open_from: Vec<usize> = (0..from.len())
        .filter(|at| paired.get(*at).is_some_and(Option::is_none))
        .collect();
    for at in &open_from {
        let Some(entry) = from.get(*at) else {
            continue;
        };
        let here: Vec<&usize> = open_from
            .iter()
            .filter(|other| of_kind(other, from, entry))
            .collect();
        let there: Vec<&usize> = open_to
            .iter()
            .filter(|other| of_kind(other, to, entry))
            .collect();
        if here.len() != there.len() {
            continue;
        }
        let counterpart = here
            .iter()
            .position(|other| *other == at)
            .and_then(|nth| there.get(nth).copied().copied());
        if let Some(slot) = paired.get_mut(*at) {
            *slot = counterpart;
        }
    }
    paired
}

/// The longest pairing of equal entries of `from` and `to` that keeps their
/// order.
fn equal_in_order(from: &[Value], to: &[Value]) -> Vec<Option<usize>> {
    // The length of the longest pairing of the entries from each index on.
    let mut longest = vec![vec![0_usize; to.len() + 1]; from.len() + 1];
    let length = |table: &[Vec<usize>], i: usize, j: usize| {
        table
            .get(i)
            .and_then(|row| row.get(j))
            .copied()
            .unwrap_or(0)
    };
    for (i, a) in from.iter().enumerate().rev() {
        for (j, b) in to.iter().enumerate().rev() {
            let best = if a == b {
                length(&longest, i + 1, j + 1) + 1
            } else {
                length(&longest, i + 1, j).max(length(&longest, i, j + 1))
            };
            if let Some(cell) = longest.get_mut(i).and_then(|row| row.get_mut(j)) {
                *cell = best;
            }
        }
    }
    let mut paired = vec![None; from.len()];
    let (mut i, mut j) = (0, 0);
    while let (Some(a), Some(b)) = (from.get(i), to.get(j)) {
        if a == b {
            if let Some(slot) = paired.get_mut(i) {
                *slot = Some(j);
            }
            (i, j) = (i + 1, j + 1);
        } else if length(&longest, i + 1, j) >= length(&longest, i, j + 1) {
            i += 1;
        } else {
            j += 1;
        }
    }
    paired
}

impl Place {
    /// The place of the attribute `name` of `stored`.
    fn under(&self, stored: &Value, name: &str) -> Self {
        let mut path = self.path.clone();
        path.push(name.to_owned());
        let named = stored.pointer("/name/value").and_then(Value::as_str);
        Self {
            path,
            node: named.map(str::to_owned).or_else(|| self.node.clone()),
        }
    }

    fn unplaced(self) -> Unplaced {
        Unplaced {
            path: self.path,
            node: self.node,
        }
    }

    /// `stored` with what `wanted` changes of `shown`.
    fn carried(&self, stored: &Value, shown: &Value, wanted: &Value) -> Result<Value, Unplaced> {
        if shown == wanted {
            return Ok(stored.clone());
        }
        match (stored, shown, wanted) {
            (Value::Object(held), Value::Object(from), Value::Object(to))
                if kind(stored).0 == kind(shown).0 && kind(shown).0 == kind(wanted).0 =>
            {
                self.object(stored, held, from, to)
            }
            // A value of another class, or a datum: the person's own replaces it.
            _ => Ok(wanted.clone()),
        }
    }

    /// The members of `held` with what `to` changes of `from`; `stored` is
    /// the object `held` are the members of.
    fn object(
        &self,
        stored: &Value,
        held: &Map<String, Value>,
        from: &Map<String, Value>,
        to: &Map<String, Value>,
    ) -> Result<Value, Unplaced> {
        let mut carried = held.clone();
        let names = from
            .keys()
            .chain(to.keys().filter(|name| !from.contains_key(*name)));
        for name in names {
            let (before, after, kept) = (from.get(name), to.get(name), held.get(name));
            if before == after {
                continue;
            }
            let place = self.under(stored, name);
            let next = if [before, after].into_iter().flatten().any(Value::is_array) {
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
                    // The form showed nothing here, and the object holds something.
                    (Some(kept), None, Some(after)) if kept != after => {
                        return Err(place.unplaced());
                    }
                    (_, _, after) => after.cloned(),
                }
            };
            match next {
                Some(next) => carried.insert(name.clone(), next),
                None => carried.remove(name),
            };
        }
        Ok(Value::Object(carried))
    }

    /// The entries of `held` with what `to` changes of `from`: an entry the
    /// person took away goes, a changed one changes, and a new one stands
    /// after the entry it follows.
    fn list(&self, held: &[Value], from: &[Value], to: &[Value]) -> Result<Vec<Value>, Unplaced> {
        let in_held = pairs(from, held);
        let in_from = pairs(to, from);
        let place_of = |at: usize| in_held.get(at).copied().flatten();
        let unplaced = || self.clone().unplaced();
        let mut next: Vec<Option<Value>> = held.iter().cloned().map(Some).collect();
        for (at, before) in from.iter().enumerate() {
            let after = in_from
                .iter()
                .position(|counterpart| *counterpart == Some(at))
                .and_then(|entry| to.get(entry));
            if after == Some(before) {
                continue;
            }
            // Which of several entries of a kind went and which one changed is not certain.
            let uncertain = after.is_none()
                && to.iter().zip(&in_from).any(|(entry, counterpart)| {
                    counterpart.is_none() && kind(entry) == kind(before)
                });
            let slot = place_of(at).filter(|_| !uncertain).ok_or_else(unplaced)?;
            let kept = held.get(slot).ok_or_else(unplaced)?;
            let changed = match after {
                Some(after) => Some(self.carried(kept, before, after)?),
                None => None,
            };
            if let Some(entry) = next.get_mut(slot) {
                *entry = changed;
            }
        }
        // Where in `held` each new entry stands: after the entry it follows, first when it
        // leads the entries the form shows, and last when the form shows none.
        let leading = if in_from.iter().any(Option::is_some) {
            0
        } else {
            held.len()
        };
        let mut added: Vec<(usize, &Value)> = Vec::new();
        let mut after = None;
        for (entry, counterpart) in to.iter().zip(&in_from) {
            match counterpart {
                Some(at) => after = place_of(*at).or(after),
                None => added.push((after.map_or(leading, |slot| slot + 1), entry)),
            }
        }
        let mut list = Vec::with_capacity(next.len() + added.len());
        for slot in 0..=held.len() {
            list.extend(
                added
                    .iter()
                    .filter(|(at, _)| *at == slot)
                    .map(|(_, entry)| (*entry).clone()),
            );
            list.extend(next.get_mut(slot).and_then(Option::take));
        }
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// `stored` carried over the difference of `shown` and `wanted`.
    fn next(stored: &Value, shown: &Value, wanted: &Value) -> Result<Value, Unplaced> {
        Place::default().carried(stored, shown, wanted)
    }

    fn element(node: &str, name: &str, value: &str) -> Value {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": node,
            "name": {"_type": "DV_TEXT", "value": name},
            "value": {"_type": "DV_TEXT", "value": value},
        })
    }

    fn tree(items: &[Value]) -> Value {
        json!({"_type": "ITEM_TREE", "items": items})
    }

    #[test]
    fn an_object_left_alone_is_the_stored_one_whatever_the_form_writes() {
        let stored = json!({"_type": "PERSON", "name": {"_type": "DV_CODED_TEXT", "value": "a"}});
        let shown = json!({"_type": "PERSON", "name": {"_type": "DV_TEXT", "value": "a"}});
        assert_eq!(next(&stored, &shown, &shown), Ok(stored));
    }

    #[test]
    fn a_changed_member_leaves_what_the_form_does_not_show() {
        let stored = json!({"_type": "DV_QUANTITY", "magnitude": 5, "units": "mg", "accuracy": 1});
        let shown = json!({"_type": "DV_QUANTITY", "magnitude": 5, "units": "mg"});
        let wanted = json!({"_type": "DV_QUANTITY", "magnitude": 6, "units": "mg"});
        assert_eq!(
            next(&stored, &shown, &wanted),
            Ok(json!({"_type": "DV_QUANTITY", "magnitude": 6, "units": "mg", "accuracy": 1}))
        );
    }

    #[test]
    fn a_member_the_change_takes_away_goes() {
        let stored = json!({"_type": "DV_QUANTITY", "magnitude": 5, "normal_status": "H"});
        let wanted = json!({"_type": "DV_QUANTITY", "magnitude": 6});
        assert_eq!(next(&stored, &stored, &wanted), Ok(wanted));
    }

    /// A coded name the form shows as text is the person's own text once they
    /// change it, and stays coded until then.
    #[test]
    fn a_value_the_form_shows_as_another_class_is_replaced_whole() {
        let stored = json!({"name": {"_type": "DV_CODED_TEXT", "value": "a", "code": "1"}});
        let shown = json!({"name": {"_type": "DV_TEXT", "value": "a"}});
        let wanted = json!({"name": {"_type": "DV_TEXT", "value": "b"}});
        assert_eq!(next(&stored, &shown, &wanted), Ok(wanted));
    }

    #[test]
    fn a_change_in_a_list_leaves_its_other_entries_and_their_names() {
        let stored = tree(&[
            element("at1", "By hand", "x"),
            element("at2", "Also by hand", "y"),
        ]);
        let shown = tree(&[element("at1", "One", "x"), element("at2", "Two", "y")]);
        let wanted = tree(&[element("at1", "One", "x"), element("at2", "Two", "z")]);
        assert_eq!(
            next(&stored, &shown, &wanted),
            Ok(tree(&[
                element("at1", "By hand", "x"),
                element("at2", "Also by hand", "z"),
            ]))
        );
    }

    #[test]
    fn an_entry_taken_away_goes_and_an_entry_the_form_does_not_show_stays() {
        let hidden = element("at9", "Hidden", "h");
        let (a, b) = (element("at1", "One", "x"), element("at2", "Two", "y"));
        let stored = tree(&[a.clone(), hidden.clone(), b.clone()]);
        let shown = tree(&[a, b.clone()]);
        assert_eq!(
            next(&stored, &shown, &tree(std::slice::from_ref(&b))),
            Ok(tree(&[hidden, b]))
        );
    }

    #[test]
    fn a_new_entry_stands_after_the_one_it_follows() {
        let (a, new, b) = (
            element("at1", "One", "x"),
            element("at5", "New", "n"),
            element("at2", "Two", "y"),
        );
        let stored = tree(&[a.clone(), b.clone()]);
        let wanted = tree(&[a, new, b]);
        assert_eq!(next(&stored, &stored, &wanted), Ok(wanted));
    }

    /// The form shows none of the list, so a first entry stands last and the
    /// hidden ones stay.
    #[test]
    fn a_first_entry_of_a_list_the_form_shows_empty_joins_the_hidden_ones() {
        let (hidden, new) = (element("at9", "Hidden", "h"), element("at1", "New", "n"));
        let stored = tree(std::slice::from_ref(&hidden));
        let shown = json!({"_type": "ITEM_TREE"});
        assert_eq!(
            next(&stored, &shown, &tree(std::slice::from_ref(&new))),
            Ok(tree(&[hidden, new]))
        );
    }

    #[test]
    fn a_change_to_a_repeated_entry_changes_that_one() {
        let stored = tree(&[element("at1", "One", "x"), element("at1", "One", "y")]);
        let wanted = tree(&[element("at1", "One", "x"), element("at1", "One", "z")]);
        assert_eq!(next(&stored, &stored, &wanted), Ok(wanted));
    }

    /// Of two alike entries one went and one changed: which is not certain, so
    /// the change is refused and never guessed.
    #[test]
    fn a_change_with_no_one_place_is_refused_and_names_its_node() {
        let mut stored = tree(&[element("at1", "One", "x"), element("at1", "One", "y")]);
        stored["name"] = json!({"_type": "DV_TEXT", "value": "Tree"});
        let mut wanted = stored.clone();
        wanted["items"] = json!([element("at1", "One", "z")]);
        let refused = next(&stored, &stored, &wanted).expect_err("no one place");
        assert_eq!(refused.path, ["items"]);
        assert_eq!(refused.node.as_deref(), Some("Tree"));
        assert!(!format!("{refused:?} {refused}").contains("Tree"));
    }

    /// Two hidden-from-each-other entries of a kind: the changed one cannot
    /// be told, since the form shows one of them in its own way.
    #[test]
    fn a_changed_entry_among_more_of_its_kind_than_the_form_shows_is_refused() {
        let stored = tree(&[element("at1", "A", "x"), element("at1", "B", "x")]);
        let shown = tree(&[element("at1", "One", "x")]);
        let wanted = tree(&[element("at1", "One", "y")]);
        assert!(next(&stored, &shown, &wanted).is_err());
    }

    #[test]
    fn a_member_the_form_does_not_show_is_never_overwritten() {
        let stored = json!({"_type": "ELEMENT", "null_reason": "hidden"});
        let shown = json!({"_type": "ELEMENT"});
        let wanted = json!({"_type": "ELEMENT", "null_reason": "new"});
        let refused = next(&stored, &shown, &wanted).expect_err("it would be lost unseen");
        assert_eq!(refused.path, ["null_reason"]);
    }

    #[test]
    fn a_typed_object_is_carried_as_its_class() {
        use openehr_rm::v1_2::data_types::text::dv_text::DvText;
        let text = |value: Value| -> DvText { from_canonical_value(&value).expect("a text") };
        let stored = text(json!({"_type": "DV_TEXT", "value": "a", "formatting": "plain"}));
        let shown = text(json!({"_type": "DV_TEXT", "value": "a"}));
        let wanted = text(json!({"_type": "DV_TEXT", "value": "b"}));
        let carried = carry(&stored, &shown, &wanted).expect("carried");
        assert_eq!(
            to_canonical_value(&carried),
            json!({"_type": "DV_TEXT", "value": "b", "formatting": "plain"})
        );
    }
}
