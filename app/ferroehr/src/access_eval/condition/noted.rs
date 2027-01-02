// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals of a request: what decided each, for the access record, and
//! what the caller was told.

use std::sync::PoisonError;

use openehr_rm::draft::access_control::access_control::access_justification::AccessJustification;
use openehr_rm::draft::access_control::terminology::Refusal;

use crate::access_eval::care_tie::Cared;
use crate::access_eval::condition::{RequestAccess, records};
use crate::access_eval::procedure::{Lifted, Outcome, Verdict};
use crate::access_eval::scope::Item;
use crate::ids::EhrId;

/// A refusal of an EHR, as it was decided and as the caller was told.
///
/// The two differ where the first is not to be seen
/// ([`crate::access_eval::procedure::answer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noted {
    /// The refusal code.
    pub refusal: Refusal,
    /// The positions of the directives the deciding rule rests on.
    pub by: Vec<usize>,
    /// The refusal the caller was told.
    pub told: Refusal,
    /// The positions of the directives the rule of [`Self::told`] rests on.
    pub told_by: Vec<usize>,
}

impl RequestAccess {
    /// Whether the caller may override an opt-out in an emergency (EHDS Art.
    /// 10(2)); the verdicts of every other caller lift none.
    #[must_use]
    pub fn may_override_opt_out(&self) -> bool {
        self.opt_out_override
    }

    /// Whether the request states an emergency of the controller's policy with
    /// a reason, by a caller who may override an opt-out in one (EHDS Art.
    /// 10(2)); a verdict of any other request lifts none.
    ///
    /// It reads the request and the policy alone, so it is the same whatever
    /// any person opted out of.
    pub(crate) fn states_an_emergency_over_opt_outs(&self) -> bool {
        let stated = |justification: &AccessJustification| {
            let mut codes = justification.purposes.iter();
            justification.emergency
                && codes.any(|coded| {
                    Some(coded.defining_code.code_string.as_str()) == self.purpose.as_deref()
                })
        };
        self.opt_out_override
            && self.reason.is_some()
            && self.policy().justifications.iter().any(stated)
    }

    /// Those of `ehr_ids` this request reached by lifting the opt-out of
    /// their person, each given once in a request, in the order given.
    ///
    /// It reads the verdicts the request holds and asks the store nothing. An
    /// EHR of which the verdict admits nothing was not reached.
    pub(crate) fn newly_overridden(&self, ehr_ids: &[EhrId]) -> Vec<EhrId> {
        if !self.opt_out_override {
            return Vec::new();
        }
        let lifted: Vec<EhrId> = ehr_ids
            .iter()
            .copied()
            .filter(|ehr_id| self.reached_over_an_opt_out(*ehr_id))
            .collect();
        let mut recorded = self
            .recorded
            .overridden
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        lifted
            .into_iter()
            .filter(|ehr_id| recorded.insert(*ehr_id))
            .collect()
    }

    /// Whether the verdict the request holds of `ehr_id` lifted the opt-out of
    /// its person and admits some of its data.
    pub(crate) fn reached_over_an_opt_out(&self, ehr_id: EhrId) -> bool {
        self.verdict(ehr_id)
            .is_some_and(|verdict| verdict.lifted.contains(&Lifted::OptOut) && verdict.admits_any())
    }

    /// What the caller is told of `item` under `verdict`, the verdict of
    /// `ehr_id` ([`Verdict::answer`]), noting the deciding refusal for the access record of the request (EHDS Annex II 3.2): the
    /// first refusal of an EHR is the one its record names.
    pub fn note(&self, ehr_id: EhrId, verdict: &Verdict, item: &Item<'_>) -> Outcome {
        self.note_under(Some(ehr_id), verdict, item)
    }

    /// The answer to a request of this caller that names no EHR, such as an
    /// EHR create or a query with no single-EHR scope, noted for the access
    /// record as [`Self::note`] notes one: a confined caller reaches one EHR,
    /// and a request naming none names no EHR of its own
    /// (`refused-not-subject`, or `refused-not-represented` for a
    /// representative, step 0); any other caller is judged on each EHR the
    /// operation reaches.
    pub fn judge_unnamed(&self) -> Outcome {
        // NOTE: our own design (#5606, #5609), the evaluator alone holds a confined caller to
        // its one EHR, so a request that names no EHR is judged here.
        if !self.confined() {
            return Outcome::Admit;
        }
        let verdict = self.judge_as(&records::Held::default(), None, &Cared::No);
        self.note_under(None, &verdict, &Item::Ehr)
    }

    /// [`Self::note`] under `ehr_id`, `None` for a request naming no EHR.
    fn note_under(&self, ehr_id: Option<EhrId>, verdict: &Verdict, item: &Item<'_>) -> Outcome {
        let rule = verdict.rule_for(item);
        let outcome = rule.map_or(verdict.otherwise, |rule| rule.then);
        let refusal = match outcome {
            Outcome::Admit => {
                self.recorded.lifted.note(ehr_id, verdict, item);
                return outcome;
            }
            Outcome::Absent(refusal) | Outcome::Refused(refusal) => refusal,
        };
        let answer = verdict.answer(item);
        let told = match answer.outcome {
            Outcome::Admit => refusal,
            Outcome::Absent(told) | Outcome::Refused(told) => told,
        };
        self.recorded
            .refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(ehr_id)
            .or_insert_with(|| Noted {
                refusal,
                by: rule.map_or_default(|rule| rule.by.clone()),
                told,
                told_by: answer.rule.map_or_default(|rule| rule.by.clone()),
            });
        answer.outcome
    }
}
