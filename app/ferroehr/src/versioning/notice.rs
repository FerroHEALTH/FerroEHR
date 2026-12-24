// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a commit says of content it accepted and nobody checked.
//!
//! The commit's answer counts the notices and the notices resource of the
//! version lists them. They never stand in the COMPOSITION. No openEHR spec
//! governs either: our own design (#8189).

use openehr_sdt::flat::validation::unchecked::UncheckedCode;
use serde::{Deserialize, Serialize};

/// One thing a commit accepted without anyone checking it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Notice {
    /// A code nobody could check.
    NotChecked {
        /// Whether the count of the commit's answer holds it.
        counted: bool,
        /// The archetype path of the node that holds the code.
        path: String,
        /// The terminology the code names.
        terminology: String,
        /// The code.
        code: String,
        /// The terminologies the template constrains it to.
        constrained_to: Vec<String>,
        /// Why nobody could check it.
        reason: Unchecked,
    },
}

/// Why nobody could check a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unchecked {
    /// Its terminology has another name than the constraint gives, and both
    /// may mean one terminology (BASE `master05-identification_package.adoc`
    /// §Equivalence).
    OtherTerminologyName,
}

impl std::fmt::Debug for Notice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::NotChecked { path, reason, .. } = self;
        f.debug_struct("NotChecked")
            .field("path", path)
            .field("reason", reason)
            .finish_non_exhaustive()
    }
}

impl From<UncheckedCode> for Notice {
    fn from(unchecked: UncheckedCode) -> Self {
        Self::NotChecked {
            counted: true,
            path: unchecked.path,
            terminology: unchecked.terminology,
            code: unchecked.code,
            constrained_to: unchecked.named,
            reason: Unchecked::OtherTerminologyName,
        }
    }
}

/// How many notices of `notices` a commit's answer counts as not checked.
#[must_use]
pub fn not_checked(notices: &[Notice]) -> usize {
    notices
        .iter()
        .filter(|notice| {
            let Notice::NotChecked { counted, .. } = notice;
            *counted
        })
        .count()
}
