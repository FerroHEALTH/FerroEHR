// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The import page's check: what the viewer found of an EHR Extract before
//! its import, named by what failed and never by the extract's content.
//! No specification governs the page: our own design.

use serde::Serialize;

use crate::cdr::import::{Contents, Found};

/// What the check found, as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// The composition versions the extract carries.
    pub compositions: usize,
    /// Why the import would be refused, when it would.
    pub refusal: Option<Refusal>,
    /// The templates the compositions name that the CDR does not hold, each
    /// once and sorted.
    pub missing_templates: Vec<String>,
}

/// Why the import would be refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// The file is no EHR Extract of a whole EHR.
    Malformed,
    /// The CDR already holds the EHR or an EHR for its subject.
    Held,
}

impl Check {
    /// The check of a file that is no EHR Extract of a whole EHR.
    #[must_use]
    pub fn malformed() -> Self {
        Self {
            compositions: 0,
            refusal: Some(Refusal::Malformed),
            missing_templates: Vec::new(),
        }
    }

    /// The check of an extract that carries `contents`, of which the CDR
    /// answered `found`.
    #[must_use]
    pub fn of(contents: &Contents, found: Found) -> Self {
        Self {
            compositions: contents.compositions,
            refusal: found.held.then_some(Refusal::Held),
            missing_templates: found.missing_templates,
        }
    }
}
