// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a caller is told of a verdict, which is not always why it refuses.
//!
//! "The fact that a natural person has restricted access under the first
//! paragraph shall not be visible to healthcare providers" (Regulation (EU)
//! 2025/327, Art. 8). So a caller whom a later step refuses the same data is
//! told that step's refusal, with its grounds, as for a record nobody
//! restricted. The data read as absent only where the caller would be served
//! them otherwise. An opt-out (Art. 10) is answered alike. The access record
//! names the restriction, and the decision is the same: refused.
//!
//! One record is answered as one. Where the whole record reads as absent to
//! the caller, so does every object in it, whatever a later step says of that
//! object: a refusal of one object of a record that does not exist would say
//! that it does.
//!
//! No openEHR specification governs the answer: our own design (#8052).

use crate::access_eval::procedure::{Outcome, Rule, Verdict};
use crate::access_eval::scope::Item;

/// What a caller is told of one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'v> {
    /// The outcome told.
    pub outcome: Outcome,
    /// The rule it is of; `None` for the default answer.
    pub rule: Option<&'v Rule>,
}

/// Whether `rule` hides data on the subject's word, a fact no answer shows.
const fn is_hidden(rule: &Rule) -> bool {
    matches!(rule.then, Outcome::Absent(refusal) if refusal.is_invisible())
}

impl Verdict {
    /// What the caller is told of `item`: [`Self::outcome`], or for data a
    /// restriction or an opt-out hides, the refusal the other steps give it,
    /// when they refuse it too and the record itself does not read as absent.
    #[must_use]
    pub fn answer(&self, item: &Item<'_>) -> Answer<'_> {
        let told = |rule: Option<&'_ Rule>| rule.map_or(self.otherwise, |rule| rule.then);
        let deciding = self.rule_for(item);
        let own = Answer {
            outcome: told(deciding),
            rule: deciding,
        };
        if !deciding.is_some_and(is_hidden) {
            return own;
        }
        if *item != Item::Ehr && matches!(self.answer(&Item::Ehr).outcome, Outcome::Absent(_)) {
            return own;
        }
        let other = self
            .rules
            .iter()
            .find(|rule| !is_hidden(rule) && rule.when.holds(item));
        match told(other) {
            Outcome::Refused(refusal) => Answer {
                outcome: Outcome::Refused(refusal),
                rule: other,
            },
            Outcome::Admit | Outcome::Absent(_) => own,
        }
    }
}
