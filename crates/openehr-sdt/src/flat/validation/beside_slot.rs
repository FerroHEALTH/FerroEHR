// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of an archetype that a template both names and takes in an open slot
//! beside the named one.
//!
//! The slot stays in the template beside the archetypes that fill it (AOM 1.4
//! `c_attribute.adoc`), and nothing in an entry under another name says which of
//! the two it is.

use super::compiled::{ClosedPlan, GroupPlan};
use super::fillers::Sharing;
use super::unchecked::UncheckedCode;
use super::{Question, ValidationMessage, Validator};
use crate::flat::instance::Instance;
use crate::flat::webtemplate::constraint::WebTemplateClosedAttribute;
use crate::flat::webtemplate::model::WebTemplateNode;

/// What a part of the walk found and asked.
pub(super) struct Found {
    /// What the template refuses.
    pub(super) refused: Vec<ValidationMessage>,
    /// What a terminology server is to be asked.
    bindings: Vec<Question>,
    /// The codes nobody can judge.
    pub(super) unchecked: Vec<UncheckedCode>,
}

/// The entries of one archetype in a container of which nothing says whether they are the
/// objects the template names or fill a slot beside them.
pub(super) struct Shared {
    /// The closed attribute, by its index in [`Compiled::closed`].
    ///
    /// [`Compiled::closed`]: super::compiled::Compiled::closed
    pub(super) closed: usize,
    /// The container, by its index among those of the attribute.
    pub(super) container: usize,
    /// The archetype, by its index in [`ClosedPlan::shares`].
    pub(super) share: usize,
    /// How many carry the name the template gives, which are none of these.
    pub(super) named: usize,
    /// What the walk found of those that hold to the named objects.
    pub(super) sound: Vec<Found>,
    /// What it found of the others.
    pub(super) others: Vec<Found>,
}

impl Validator {
    /// How much the walk has found and asked so far.
    pub(super) fn said(&self) -> (usize, usize, usize) {
        (self.out.len(), self.bindings.len(), self.unchecked.len())
    }

    /// Takes out what the walk found and asked after `before`.
    pub(super) fn take_after(&mut self, before: (usize, usize, usize)) -> Found {
        Found {
            refused: self.out.split_off(before.0),
            bindings: self.bindings.split_off(before.1),
            unchecked: self.unchecked.split_off(before.2),
        }
    }

    /// Puts back what [`Self::take_after`] took out.
    pub(super) fn put_back(&mut self, found: Found) {
        self.out.extend(found.refused);
        self.bindings.extend(found.bindings);
        self.unchecked.extend(found.unchecked);
    }

    /// Checks each of `entries`, which are the named `members` or fill a slot, against
    /// what the template says of the members, and keeps what it finds for
    /// [`Self::settle_shared`].
    pub(super) fn walk_shared<'i, I: Instance<'i>>(
        &mut self,
        entries: Vec<I>,
        group: &GroupPlan,
        members: &[&WebTemplateNode],
    ) -> (Vec<Found>, Vec<Found>) {
        let walked = entries.into_iter().map(|node| {
            let before = self.said();
            self.walk_matched(node, group, members);
            self.take_after(before)
        });
        walked.partition(|found| found.refused.is_empty())
    }

    /// Says what the walk of the `shared` entries of `container` found, now that all of
    /// its entries are known.
    ///
    /// Those that do not hold to their named entry fill the slots, and are refused where
    /// these have no room for them. Of those that do, exactly as many as no slot has
    /// room for are the named entry; where more do, nothing says whose their terminology
    /// questions are.
    pub(super) fn settle_shared<'i, I: Instance<'i>>(
        &mut self,
        container: I,
        ca: &WebTemplateClosedAttribute,
        closed: &ClosedPlan,
        shared: Vec<Shared>,
    ) {
        let sharing = Sharing::of(container, ca, closed, self.relax_lower_bounds);
        let limits = |less: Option<usize>| {
            shared.iter().enumerate().map(move |(at, one)| {
                let sound = one.named + one.sound.len();
                (
                    one.share,
                    sound.saturating_sub(usize::from(less == Some(at))),
                )
            })
        };
        let holds = sharing.holds(limits(None));
        let each = shared.iter().enumerate();
        let spare =
            each.map(|(at, one)| holds && !one.sound.is_empty() && sharing.holds(limits(Some(at))));
        let open: Vec<bool> = spare.collect();
        for (one, open) in shared.into_iter().zip(open) {
            for mut found in one.sound {
                for question in &mut found.bindings {
                    question.may_fill_slot |= open;
                }
                self.put_back(found);
            }
            if !holds {
                for found in one.others {
                    self.put_back(found);
                }
            }
        }
    }
}

/// Adds to `counts`, the fillers of each slot of `ca`, the entries its named siblings
/// leave to the slots, and returns the slots that one of theirs may fill.
///
/// Each slot that takes the archetype takes what it has room for; what none has
/// room for is counted in the first of them.
pub(super) fn share_out<'i, I: Instance<'i>>(
    container: I,
    ca: &WebTemplateClosedAttribute,
    closed: &ClosedPlan,
    counts: &mut [usize],
) -> Vec<usize> {
    let mut filled = Vec::new();
    for share in &closed.shares {
        let of_archetype = |child: &I| child.str_at("archetype_node_id") == Some(share.id.as_str());
        let children = container.objects(&closed.attribute).into_iter();
        let held = children.filter(of_archetype).count();
        let mut left = share.most.map_or(0, |most| held.saturating_sub(most));
        let mut to_spare = held.saturating_sub(share.least);
        // A slot that has to be filled comes first.
        for &at in &share.slots {
            let demanded = ca.slots.get(at).is_some_and(|slot| slot.min >= 1);
            if let Some(count) = counts.get_mut(at)
                && demanded
                && *count == 0
                && to_spare > 0
                && !filled.contains(&at)
            {
                to_spare -= 1;
                filled.push(at);
                let one = left.min(1);
                *count += one;
                left -= one;
            }
        }
        for &at in &share.slots {
            let most = ca.slots.get(at).map(|slot| usize::try_from(slot.max));
            if let (Some(count), Some(most)) = (counts.get_mut(at), most) {
                // `-1`, no upper limit, is no `usize`.
                let room = most.map_or(left, |most| most.saturating_sub(*count));
                let taken = left.min(room);
                *count += taken;
                left -= taken;
            }
        }
        if let Some(count) = share.slots.first().and_then(|&at| counts.get_mut(at)) {
            *count += left;
        }
    }
    filled
}
