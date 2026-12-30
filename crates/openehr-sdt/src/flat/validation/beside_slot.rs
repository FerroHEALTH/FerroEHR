// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of an archetype that a template both names and takes in an open slot
//! beside the named one.
//!
//! The slot stays in the template beside the archetypes that fill it (AOM 1.4
//! `c_attribute.adoc`), and nothing in an entry under another name says which of
//! the two it is.

use super::compiled::{ClosedPlan, GroupPlan};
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

    /// Checks `matched`, more than the named `members` take, of which the template
    /// demands `least`: that many have to hold to what it says of them.
    ///
    /// The others fill the slot. Where more than `least` hold to it, nothing says
    /// which of them their terminology questions are asked for.
    pub(super) fn walk_shared<'i, I: Instance<'i>>(
        &mut self,
        matched: Vec<I>,
        least: usize,
        group: &GroupPlan,
        members: &[&WebTemplateNode],
    ) {
        let asked = self.bindings.len();
        let mut sound = 0;
        let mut others = Vec::new();
        for node in matched {
            let before = self.said();
            self.walk_matched(node, group, members);
            if self.out.len() == before.0 {
                sound += 1;
            } else {
                others.push(self.take_after(before));
            }
        }
        if sound < least {
            for found in others {
                self.put_back(found);
            }
        } else if sound > least {
            for question in self.bindings.iter_mut().skip(asked) {
                question.may_fill_slot = true;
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
