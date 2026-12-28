// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! RM/BASE class-invariant contract (hand-written spec behaviour).
//!
//! The invariant SET is the specification's own: every check corresponds to a
//! named invariant in an RM/BASE class page's §Invariants section
//! (`docs/specs/openehr/{RM,BASE}/docs/UML/classes/`), and each impl cites the
//! page and invariant name it enforces. What the specifications leave
//! underdetermined is the *algorithm* — openEHR's AOM2 `validation` spec covers
//! ARCHETYPE validation, not RM-instance validation — so the traversal,
//! violation shape and sub-path reporting below are our own design; a NOTE
//! comment in the impls flags each such choice.

/// What a violation finds of the value it names.
///
/// RM common master06 §Incomplete Content: in an `incomplete` commit "data may be
/// missing, but it may not be wrong", so a draft is refused for the second alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// A value that is there breaks the rule, whatever else is filled in.
    Wrong,
    /// The rule fails for want of a value, and filling it in can satisfy it.
    Missing,
}

/// An RM class-invariant violation: a human-readable message plus the RM
/// sub-path (relative to the value being checked) it applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvariantViolation {
    /// The RM sub-path the violation applies to, relative to the value being
    /// checked (empty = the value itself).
    pub path: String,
    /// The human-readable violation message (the uniform
    /// `Invariant <Name> failed on type <RM_TYPE>` form for invariant cores —
    /// `<Name>` is the released class table's own invariant name).
    pub message: String,
    /// Whether a value is wrong or missing.
    pub fault: Fault,
}

impl InvariantViolation {
    /// A wrong value, the value itself (no sub-path).
    #[must_use]
    pub fn here(message: impl Into<String>) -> Self {
        Self {
            path: String::new(),
            message: message.into(),
            fault: Fault::Wrong,
        }
    }

    /// A wrong value in a named sub-attribute of the value.
    #[must_use]
    pub fn at(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
            fault: Fault::Wrong,
        }
    }

    /// This violation for want of a value.
    #[must_use]
    pub fn missing(self) -> Self {
        Self {
            fault: Fault::Missing,
            ..self
        }
    }
}

/// The RM class invariants of a spec type. Implemented in `*_impl.rs` siblings.
pub trait Validate {
    /// Append this value's class-invariant violations to `out`. A value with no
    /// violations appends nothing. Implementations check only their own class
    /// invariants (not archetype constraints); the caller recurses into children.
    fn validate_invariants(&self, out: &mut Vec<InvariantViolation>);

    /// Convenience: collect this value's own invariant violations.
    #[must_use]
    fn invariants(&self) -> Vec<InvariantViolation> {
        let mut out = Vec::new();
        self.validate_invariants(&mut out);
        out
    }
}
