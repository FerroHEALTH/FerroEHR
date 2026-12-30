// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether the entries of a container can be put into its open slots, each slot
//! within its own occurrences (AOM 1.4 `c_attribute.adoc`).
//!
//! Nothing in an entry says which of the slots that take it is meant, so the slots
//! refuse a container only where no way to share its entries out holds. No openEHR
//! spec governs how one is found: our own design.

use std::collections::{BTreeMap, BTreeSet};

use super::compiled::ClosedPlan;
use crate::flat::instance::Instance;
use crate::flat::webtemplate::constraint::WebTemplateClosedAttribute;

/// An open slot, or the objects of one archetype beside slots that take it too.
#[derive(Clone)]
struct Place {
    least: usize,
    /// `None` for no upper limit.
    most: Option<usize>,
}

/// Entries that the same places take.
#[derive(Clone)]
struct Kind {
    /// How many of them each of those places holds.
    held: BTreeMap<usize, usize>,
    /// How many no place holds yet.
    loose: usize,
}

impl Kind {
    /// The places that hold any of them.
    fn placed(&self) -> Vec<usize> {
        let held = self.held.iter().filter(|(_, count)| **count > 0);
        held.map(|(place, _)| *place).collect()
    }
}

/// The entries of one container on their way into its places.
#[derive(Clone)]
pub(super) struct Sharing {
    /// How many of the places are slots; the shares of the attribute follow them.
    slots: usize,
    places: Vec<Place>,
    kinds: Vec<Kind>,
}

impl Sharing {
    /// Puts one more entry of `kind` into `place`, or takes one out.
    fn change(&mut self, kind: usize, place: usize, by: isize) {
        let held = self.kinds.get_mut(kind);
        if let Some(count) = held.and_then(|kind| kind.held.get_mut(&place)) {
            *count = count.saturating_add_signed(by);
        }
    }

    fn has_room(&self, place: usize) -> bool {
        let held = self.kinds.iter().filter_map(|kind| kind.held.get(&place));
        let most = self.places.get(place).and_then(|place| place.most);
        most.is_none_or(|most| held.sum::<usize>() < most)
    }

    /// Gives `place` one entry more: a loose one, or one of a place that gets another
    /// for it. `passed` are the places already asked.
    fn supply(&mut self, place: usize, passed: &mut BTreeSet<usize>) -> bool {
        if !passed.insert(place) {
            return false;
        }
        for at in 0..self.kinds.len() {
            let taken = self.kinds.get_mut(at);
            let Some(kind) = taken.filter(|kind| kind.held.contains_key(&place)) else {
                continue;
            };
            if kind.loose > 0 {
                kind.loose -= 1;
                self.change(at, place, 1);
                return true;
            }
            for from in kind.placed() {
                if self.supply(from, passed) {
                    self.change(at, from, -1);
                    self.change(at, place, 1);
                    return true;
                }
            }
        }
        false
    }

    /// Finds a place for one entry of the kind `at`: one with room, or one whose entry
    /// finds another. `passed` are the places already asked.
    fn settle(&mut self, at: usize, passed: &mut BTreeSet<usize>) -> bool {
        let places = self.kinds.get(at).map_or_default(|kind| {
            let places = kind.held.keys().copied();
            places.collect::<Vec<_>>()
        });
        for place in places {
            if !passed.insert(place) {
                continue;
            }
            if self.has_room(place) {
                self.change(at, place, 1);
                return true;
            }
            for other in 0..self.kinds.len() {
                let kind = self.kinds.get(other);
                let holds = kind.is_some_and(|kind| kind.held.get(&place).is_some_and(|n| *n > 0));
                if holds && self.settle(other, passed) {
                    self.change(other, place, -1);
                    self.change(at, place, 1);
                    return true;
                }
            }
        }
        false
    }

    /// Whether every place gets as many as it needs and every entry a place, with the
    /// objects of the share `at` taking at most `most` for each `(at, most)` of `limits`.
    ///
    /// No step takes an entry from a place without giving it another, so what the
    /// first loop fills stays filled.
    pub(super) fn holds(&self, limits: impl IntoIterator<Item = (usize, usize)>) -> bool {
        let mut trial = self.clone();
        for (at, limit) in limits {
            if let Some(place) = trial.places.get_mut(self.slots.saturating_add(at)) {
                place.most = Some(place.most.map_or(limit, |most| most.min(limit)));
            }
        }
        trial.fill()
    }

    fn fill(&mut self) -> bool {
        let short = |place: &Place| place.most.is_some_and(|most| most < place.least);
        if self.places.iter().any(short) {
            return false;
        }
        for place in 0..self.places.len() {
            let least = self.places.get(place).map_or(0, |place| place.least);
            for _ in 0..least {
                if !self.supply(place, &mut BTreeSet::new()) {
                    return false;
                }
            }
        }
        for at in 0..self.kinds.len() {
            let loose = self.kinds.get(at).map_or(0, |kind| kind.loose);
            for _ in 0..loose {
                if !self.settle(at, &mut BTreeSet::new()) {
                    return false;
                }
            }
        }
        true
    }

    /// The entries of `container` under the closed attribute `ca`, none in a place yet.
    /// Nothing has to be filled in a `draft`.
    pub(super) fn of<'i, I: Instance<'i>>(
        container: I,
        ca: &WebTemplateClosedAttribute,
        closed: &ClosedPlan,
        draft: bool,
    ) -> Self {
        let slots = ca.slots.iter().map(|slot| Place {
            least: usize::from(slot.min >= 1 && !draft),
            // `-1`, no upper limit, is no `usize`.
            most: usize::try_from(slot.max).ok(),
        });
        let named = closed.shares.iter().map(|share| Place {
            least: if draft { 0 } else { share.least },
            most: share.most,
        });
        let places = slots.chain(named).collect();
        let mut entries: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
        for child in container.objects(&closed.attribute) {
            let Some(id) = child
                .str_at("archetype_node_id")
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let mut shares = closed.shares.iter().zip(ca.slots.len()..);
            let takers = if let Some((share, own)) = shares.find(|(share, _)| share.id == id) {
                let slots = share.slots.iter().copied();
                slots.chain([own]).collect()
            } else if ca.allowed_ids.iter().any(|own| own == id) {
                continue;
            } else {
                let rm_type = child.rm_type().unwrap_or("");
                let slots = ca.slots.iter().enumerate();
                let takers = slots.filter(|(_, slot)| slot.admits(rm_type, id));
                takers.map(|(at, _)| at).collect::<Vec<_>>()
            };
            // One that no slot takes is refused on its own.
            if !takers.is_empty() {
                *entries.entry(takers).or_default() += 1;
            }
        }
        let kinds = entries.into_iter().map(|(places, loose)| Kind {
            held: places.into_iter().map(|place| (place, 0)).collect(),
            loose,
        });
        Self {
            slots: ca.slots.len(),
            places,
            kinds: kinds.collect(),
        }
    }
}
