// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The ADL 2 rule for whether an archetype slot admits a filler.
//!
//! ADL 2 `AM/docs/ADL2/master04.3-cadl_complex_types.adoc` §Formal Semantics
//! of include and exclude Constraints: "If an `include` or `exclude`
//! constraint is present on its own, it is understood as a recommendation,
//! i.e. it does not constitute a formal constraint for matching or
//! exclusion … The result set for such an `include` or `exclude` is the whole
//! current archetype set", and "If a substantive `include` or `exclude`
//! constraint is present with a corresponding open `exclude` or `include`,
//! respectively, the substantive constraint is considered formally binding."
//!
//! With both lists present, the pair reads as [`crate::adl14_slot::admits`]
//! reads it: the substantive list binds and an open exclude beside an include
//! does not refuse. Two substantive lists are outside the text ("Either …
//! but not both, may be 'substantive'"); both bind, since neither is a list
//! "on its own".

use crate::adl14_slot::AssertionMatch;

/// Returns whether an ADL 2 slot whose assertions read `includes` and
/// `excludes` against one filler admits that filler, under the rule of this
/// module.
#[must_use]
pub fn admits(includes: &[AssertionMatch], excludes: &[AssertionMatch]) -> bool {
    if includes.is_empty() || excludes.is_empty() {
        return true;
    }
    crate::adl14_slot::admits(includes, excludes)
}

#[cfg(test)]
mod tests {
    use super::admits;
    use crate::adl14_slot::AssertionMatch;

    const fn reads(open: bool, matched: Option<bool>) -> AssertionMatch {
        AssertionMatch { open, matched }
    }

    const HIT: AssertionMatch = reads(false, Some(true));
    const MISS: AssertionMatch = reads(false, Some(false));
    const OPEN: AssertionMatch = reads(true, Some(true));
    const UNREADABLE: AssertionMatch = reads(false, None);

    #[test]
    fn a_slot_with_no_assertions_admits_every_filler() {
        assert!(admits(&[], &[]));
    }

    #[test]
    fn a_lone_include_is_a_recommendation() {
        assert!(admits(&[HIT], &[]));
        assert!(admits(&[MISS], &[]));
        assert!(admits(&[UNREADABLE], &[]));
    }

    #[test]
    fn a_lone_exclude_is_a_recommendation() {
        assert!(admits(&[], &[HIT]));
        assert!(admits(&[], &[MISS]));
        assert!(admits(&[], &[OPEN]));
    }

    #[test]
    fn an_include_beside_an_open_exclude_binds() {
        assert!(admits(&[HIT], &[OPEN]));
        assert!(!admits(&[MISS], &[OPEN]));
    }

    #[test]
    fn an_exclude_beside_an_open_include_binds() {
        assert!(!admits(&[OPEN], &[HIT]));
        assert!(admits(&[OPEN], &[MISS]));
    }

    #[test]
    fn two_substantive_lists_both_bind() {
        assert!(admits(&[HIT], &[MISS]));
        assert!(!admits(&[HIT], &[HIT]));
        assert!(!admits(&[MISS], &[MISS]));
    }
}
