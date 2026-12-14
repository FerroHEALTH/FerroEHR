// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The ADL 1.4 rule for whether an archetype slot admits a filler, shared by
//! every evaluator of a 1.4 `ARCHETYPE_SLOT`.
//!
//! ADL 1.4 `AM/docs/ADL1.4/master05-cadl.adoc` §Archetype Slots: "every
//! constraint inside the block starting on an `allow_archetype` line contains
//! constraints that must be met by archetypes in order to fill the slot", and
//! "It is possible to limit valid slot-fillers to a single archetype simply
//! by stating a full archetype identifier with no wildcards". AOM 1.4
//! `ARCHETYPE_SLOT` (`AM/docs/UML/classes/org.openehr.am.aom14.archetype_slot.adoc`)
//! gives `includes` as the archetypes "that could be included" and `excludes`
//! as those "that cannot be included". Each list therefore binds on its own:
//! a filler matches one include when there are includes, and no exclude.
//!
//! One pairing cannot be read literally: a substantive `include` beside the
//! open `exclude` `.*` would admit nothing, since every archetype matches
//! `.*`. ADL 1.4 says nothing of the pair; ADL 2
//! (`AM/docs/ADL2/master04.3-cadl_complex_types.adoc` §Formal Semantics of
//! include and exclude Constraints) reads it as "only archetypes matching the
//! `include` constraint are allowed, and no others", and this rule does the
//! same. ADL 2's other rule there, that a list "present on its own" is a
//! recommendation, contradicts the 1.4 text above and is not applied to 1.4
//! slots.

/// How one `include` or `exclude` assertion of a slot reads against a
/// filler's archetype id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssertionMatch {
    /// Whether the assertion matches every archetype id (see [`open_pattern`]).
    pub open: bool,
    /// Whether the assertion matches the filler; `None` when it cannot be
    /// evaluated, which no include admits and every exclude refuses.
    pub matched: Option<bool>,
}

/// Returns whether a regular expression on `archetype_id/value` matches every
/// archetype id: `.*` or `.+`, with or without its `/` delimiters.
#[must_use]
pub fn open_pattern(pattern: &str) -> bool {
    let trimmed = pattern.trim();
    let body = trimmed
        .strip_prefix('/')
        .and_then(|inner| inner.strip_suffix('/'))
        .unwrap_or(trimmed);
    matches!(body, ".*" | ".+")
}

/// Returns whether a 1.4 slot whose assertions read `includes` and `excludes`
/// against one filler admits that filler, under the rule of this module.
#[must_use]
pub fn admits(includes: &[AssertionMatch], excludes: &[AssertionMatch]) -> bool {
    let named = includes.is_empty() || includes.iter().any(|m| m.matched == Some(true));
    let refused = excludes
        .iter()
        .filter(|m| includes.is_empty() || !m.open)
        .any(|m| m.matched != Some(false));
    named && !refused
}

#[cfg(test)]
mod tests {
    use super::{AssertionMatch, admits, open_pattern};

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
    fn a_lone_include_binds() {
        assert!(admits(&[HIT], &[]));
        assert!(!admits(&[MISS], &[]));
        assert!(admits(&[MISS, HIT], &[]));
    }

    #[test]
    fn a_lone_exclude_binds() {
        assert!(!admits(&[], &[HIT]));
        assert!(admits(&[], &[MISS]));
    }

    #[test]
    fn an_open_exclude_beside_an_include_leaves_the_include_binding() {
        assert!(admits(&[HIT], &[OPEN]));
        assert!(!admits(&[MISS], &[OPEN]));
    }

    #[test]
    fn an_open_exclude_on_its_own_excludes_every_filler() {
        assert!(!admits(&[], &[OPEN]));
    }

    #[test]
    fn an_open_include_beside_an_exclude_leaves_the_exclude_binding() {
        assert!(!admits(&[OPEN], &[HIT]));
        assert!(admits(&[OPEN], &[MISS]));
    }

    #[test]
    fn two_substantive_lists_both_bind() {
        assert!(admits(&[HIT], &[MISS]));
        assert!(!admits(&[HIT], &[HIT]));
        assert!(!admits(&[MISS], &[MISS]));
    }

    #[test]
    fn an_unreadable_assertion_fails_closed() {
        assert!(!admits(&[UNREADABLE], &[]));
        assert!(!admits(&[], &[UNREADABLE]));
        assert!(!admits(&[HIT], &[UNREADABLE]));
    }

    #[test]
    fn an_open_pattern_matches_every_id() {
        assert!(open_pattern(".*"));
        assert!(open_pattern(" .+ "));
        assert!(open_pattern("/.*/"));
        assert!(!open_pattern("openEHR-EHR-CLUSTER\\..*\\.v1"));
        assert!(!open_pattern(".*\\.v1"));
    }
}
