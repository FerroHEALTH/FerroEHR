// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a commit says of content it accepted and nobody checked.
//!
//! The commit's answer counts the notices and the notices resource of the
//! version lists them. They never stand in the COMPOSITION. No openEHR spec
//! governs either: our own design (#8189).

use openehr_base::validate::InvariantViolation;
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
    /// An imported version this CDR holds no operational template for, so no
    /// template checked it (#8335).
    TemplateMissing {
        /// Whether the count of the import's answer holds it.
        counted: bool,
        /// The `archetype_details.template_id` the COMPOSITION names.
        template_id: String,
    },
    /// An imported version the validation of a commit refuses. An import
    /// stores what the source committed (RM common master06 §The Copy
    /// Operation), so the version is held and says so (#8335).
    TemplateRefused {
        /// Whether the count of the import's answer holds it.
        counted: bool,
        /// The `archetype_details.template_id` the COMPOSITION names, if any.
        template_id: Option<String>,
        /// What the validation found.
        violations: Vec<Violation>,
    },
}

/// One finding of the validation of an imported version.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    /// The path of the node, empty for the COMPOSITION as a whole.
    pub path: String,
    /// What the rule asks.
    pub message: String,
}

impl std::fmt::Debug for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Violation")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl From<InvariantViolation> for Violation {
    fn from(found: InvariantViolation) -> Self {
        Self {
            path: found.path,
            message: found.message,
        }
    }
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
        match self {
            Self::NotChecked { path, reason, .. } => f
                .debug_struct("NotChecked")
                .field("path", path)
                .field("reason", reason)
                .finish_non_exhaustive(),
            Self::TemplateMissing { template_id, .. } => f
                .debug_struct("TemplateMissing")
                .field("template_id", template_id)
                .finish_non_exhaustive(),
            Self::TemplateRefused {
                template_id,
                violations,
                ..
            } => f
                .debug_struct("TemplateRefused")
                .field("template_id", template_id)
                .field("violations", violations)
                .finish_non_exhaustive(),
        }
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
        .filter(|notice| matches!(notice, Notice::NotChecked { counted: true, .. }))
        .count()
}

/// What the answer of an import counts over the versions it stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportNotices {
    /// The versions whose operational template this CDR does not hold.
    pub template_missing: usize,
    /// The versions the validation of a commit refuses.
    pub template_refused: usize,
    /// The codes nobody could check.
    pub not_checked: usize,
}

impl ImportNotices {
    /// Adds the notices of one version.
    pub(crate) fn add(&mut self, notices: &[Notice]) {
        self.not_checked += not_checked(notices);
        for notice in notices {
            match notice {
                Notice::TemplateMissing { .. } => self.template_missing += 1,
                Notice::TemplateRefused { .. } => self.template_refused += 1,
                Notice::NotChecked { .. } => {}
            }
        }
    }
}
