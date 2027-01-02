// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an apply leaves out of a message, and whose it is (#8872).
//!
//! Nothing is noted here without the patient whose statement it is, as the change worked in
//! names them. A message is applied in parts by that and not by what the store ties to the
//! `PERSON` afterwards, which may be another patient by then. No specification governs this:
//! our own design.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::super::LeftOut;
use super::parts::Tie;

/// Whose what a message says and was not applied is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum OfWhom {
    /// It cannot be told, or nothing of the message is applied: every part is still to apply.
    Untold,
    /// The patients whose statements were left out, and the `PERSON`s left as they are.
    These(BTreeSet<Tie>),
}

/// What an apply has left out so far.
#[derive(Debug, Default)]
pub(super) struct Omitted {
    kinds: BTreeSet<LeftOut>,
    patients: BTreeSet<String>,
    /// The `PERSON`s of nobody the Registry named and the policy parties.
    nobodys: BTreeSet<Uuid>,
    /// The protected `PERSON`s that keep a pseudonym the Registry says is another's, with the
    /// patients of the message it says that of.
    astray: BTreeMap<Uuid, BTreeSet<String>>,
    /// Whether one of those pseudonyms is said of no patient of the message.
    astray_untold: bool,
}

impl Omitted {
    /// Notes what the message says of `pix` and the policy party `person`.
    pub(super) fn policy_party(&mut self, person: Uuid, pix: &str) {
        self.kinds.insert(LeftOut::PolicyParty);
        self.nobodys(person, pix);
    }

    /// Notes a number stated for `pix` which `person` carries, of nobody the Registry named.
    pub(super) fn nobodys(&mut self, person: Uuid, pix: &str) {
        self.nobodys.insert(person);
        self.patients.insert(pix.to_owned());
    }

    /// Notes a number stated for `pix` that would be a way to sign in.
    pub(super) fn sign_in(&mut self, pix: &str) {
        self.kinds.insert(LeftOut::SignIn);
        self.patients.insert(pix.to_owned());
    }

    /// Notes a pseudonym `person` keeps, which the message says of `patients` is another's.
    pub(super) fn astray(&mut self, person: Uuid, patients: impl IntoIterator<Item = String>) {
        let patients: BTreeSet<String> = patients.into_iter().collect();
        self.astray_untold |= patients.is_empty();
        self.astray.entry(person).or_default().extend(patients);
    }

    /// Forgets the pseudonyms noted, which are judged anew.
    pub(super) fn judge_astray_anew(&mut self) {
        self.astray.clear();
        self.astray_untold = false;
    }

    /// Whether `person` keeps a pseudonym noted here.
    pub(super) fn is_astray(&self, person: Uuid) -> bool {
        self.astray.contains_key(&person)
    }

    /// The `PERSON`s left as they are, whose splits stay.
    pub(super) fn untouched(&self) -> Vec<Uuid> {
        let astray = self.astray.keys().copied();
        let all: BTreeSet<Uuid> = self.nobodys.iter().copied().chain(astray).collect();
        all.into_iter().collect()
    }

    /// The kinds the feed may not write, as the message row keeps them.
    pub(super) fn kinds(&self) -> Vec<&'static str> {
        let astray = (!self.astray.is_empty()).then_some(LeftOut::Pseudonym);
        let kinds = self.kinds.iter().copied().chain(astray);
        kinds.map(LeftOut::code).collect()
    }

    /// Whose it all is; untold when one thing is of no patient of the message.
    pub(super) fn of_whom(&self) -> OfWhom {
        if self.astray_untold {
            return OfWhom::Untold;
        }
        let astray = self.astray.values().flatten();
        let patients = self.patients.iter().chain(astray).cloned();
        let persons = self.untouched().into_iter().map(Tie::Person);
        OfWhom::These(patients.map(Tie::Patient).chain(persons).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{OfWhom, Omitted, Tie, Uuid};

    #[test]
    fn a_pseudonym_of_no_patient_of_the_message_leaves_it_untold_whose_it_is() {
        let person = Uuid::from_u128(1);
        let mut omitted = Omitted::default();
        omitted.nobodys(person, "a");
        let named = [Tie::Patient("a".to_owned()), Tie::Person(person)];
        assert_eq!(omitted.of_whom(), OfWhom::These(named.into()));
        omitted.astray(Uuid::from_u128(2), []);
        assert_eq!(omitted.of_whom(), OfWhom::Untold);
    }

    #[test]
    fn a_second_pseudonym_of_the_same_person_hides_no_untold_one() {
        let (person, told) = (Uuid::from_u128(1), ["a".to_owned()]);
        let mut omitted = Omitted::default();
        omitted.astray(person, []);
        omitted.astray(person, told.clone());
        assert_eq!(omitted.of_whom(), OfWhom::Untold);
        omitted.judge_astray_anew();
        omitted.astray(person, told);
        let named = [Tie::Patient("a".to_owned()), Tie::Person(person)];
        assert_eq!(omitted.of_whom(), OfWhom::These(named.into()));
        omitted.astray(person, []);
        assert_eq!(omitted.of_whom(), OfWhom::Untold);
    }
}
