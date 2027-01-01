// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the controller's rules keep a caller from writing on every record.
//!
//! A form can say so before it is filled in. Only the deny rules of the
//! `ACCESS_POLICY` are read (decision procedure, step 5), never the settings
//! of an EHR, so the answer says nothing of any record (EHDS Art. 8). No
//! openEHR spec governs this: our own design (#8288).

use openehr_rm::draft::access_control::terminology::{OperationClass, Refusal};

use super::{RequestAccess, records};
use crate::access_eval::care_tie::Cared;
use crate::access_eval::procedure::{Outcome, rules_of};
use crate::access_eval::scope::{Item, Object, Pred, Scopes};

impl RequestAccess {
    /// What the policy's rules keep the caller from writing on every record,
    /// for the purpose the request declares; `None` when they bar nothing.
    ///
    /// A rule an emergency may lift is left out, since it does not hold for
    /// every write.
    #[must_use]
    pub fn barred_writes(&self) -> Option<Barred> {
        let scopes = Scopes::new(self.categories.clone(), &[], self.classifications());
        let verdict = self.decide_for(
            OperationClass::Write,
            None,
            &Cared::No,
            &records::Held::default(),
            &scopes,
            super::query::OptOuts::Lifted,
        );
        let rules = rules_of(self.policy.as_deref());
        let standing = |at: &usize| rules.get(*at).is_some_and(|rule| !rule.emergency_override);
        let when: Vec<Pred> = verdict
            .rules
            .into_iter()
            .filter(|rule| rule.then == Outcome::Refused(Refusal::PolicyDenied))
            .filter(|rule| rule.by.iter().all(standing))
            .map(|rule| rule.when)
            .collect();
        (!when.is_empty()).then(|| Barred(Pred::any(when)))
    }
}

/// The objects a caller may write on no record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Barred(Pred);

impl Barred {
    /// Whether a new composition as `object` is one of them.
    #[must_use]
    pub fn holds(&self, object: Object<'_>) -> bool {
        self.0.holds(&Item::Object(object))
    }
}
