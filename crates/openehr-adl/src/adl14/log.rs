// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The reproducibility conversion log: every synthesised code keyed by what it
//! was minted for, so a re-conversion reuses it.
//!
//! NOTE: no openEHR spec governs reusing synthesised codes across conversions: our
//! own design.

use std::collections::BTreeMap;

/// A record of the codes a conversion synthesised, allocated outside the
/// shifted code range, so re-running is idempotent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversionLog {
    /// External terminology code (`terminology::code`, e.g. `openehr::127`) →
    /// the synthesised at-code minted for it (e.g. `at1`).
    pub external_at_codes: BTreeMap<String, String>,
    /// Value-set signature (the joined, converted member code list) → the
    /// synthesised ac-code (e.g. `ac1`).
    pub value_sets: BTreeMap<String, String>,
    /// Human-readable provenance notes for the non-mechanical decisions a
    /// conversion took (specialised-code collapse, VCOSU re-mints) — surfaced
    /// by callers into `RESOURCE_DESCRIPTION.conversion_details`.
    pub notes: Vec<String>,
}

impl ConversionLog {
    /// The synthesised at-code previously minted for `external_code`, if any.
    #[must_use]
    pub fn external_at_code(&self, external_code: &str) -> Option<&str> {
        self.external_at_codes
            .get(external_code)
            .map(String::as_str)
    }

    /// Record the at-code minted for an external code.
    pub fn record_external_at_code(&mut self, external_code: &str, at_code: &str) {
        self.external_at_codes
            .insert(external_code.to_owned(), at_code.to_owned());
    }

    /// The ac-code previously minted for a value-set `signature`, if any.
    #[must_use]
    pub fn value_set(&self, signature: &str) -> Option<&str> {
        self.value_sets.get(signature).map(String::as_str)
    }

    /// Record a provenance note.
    pub fn note(&mut self, message: String) {
        self.notes.push(message);
    }

    /// Record the ac-code minted for a value-set signature.
    pub fn record_value_set(&mut self, signature: &str, ac_code: &str) {
        self.value_sets
            .insert(signature.to_owned(), ac_code.to_owned());
    }
}
