// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The import page's check: what the CDR's dry run of an EHR Extract import
//! found, named by what failed and never by the extract's content.
//!
//! The import replays each version unchanged and does not validate it again,
//! so the check is where a template the CDR does not hold shows before the
//! import (FerroEHR #7791). No specification governs the page: our own design.

use std::collections::BTreeSet;

use http::StatusCode;
use serde::Serialize;

use crate::cdr::ehrs::{ExtractCheck, Outcome};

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
    /// The composition versions that fail the validation a commit runs.
    pub invalid: usize,
    /// The composition versions not validated, since the CDR does not hold
    /// the template they name.
    pub unvalidated: usize,
}

/// Why the import would be refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// The file is no EHR Extract the CDR reads, `400`.
    Malformed,
    /// The EHR id cannot be used, or the CDR already holds an EHR for the subject, `409`.
    Held,
    /// Any other refusal the import would answer.
    Refused,
}

impl From<ExtractCheck> for Check {
    fn from(check: ExtractCheck) -> Self {
        let refusal = check
            .refusal
            .map(|refusal| match StatusCode::from_u16(refusal.status) {
                Ok(StatusCode::BAD_REQUEST) => Refusal::Malformed,
                Ok(StatusCode::CONFLICT) => Refusal::Held,
                _ => Refusal::Refused,
            });
        let missing: BTreeSet<String> = check
            .compositions
            .iter()
            .filter(|found| found.outcome == Outcome::TemplateMissing)
            .filter_map(|found| found.template_id.clone())
            .collect();
        let counted = |outcome| {
            check
                .compositions
                .iter()
                .filter(|found| found.outcome == outcome)
                .count()
        };
        Self {
            invalid: counted(Outcome::Invalid),
            unvalidated: counted(Outcome::TemplateMissing),
            compositions: check.compositions.len(),
            refusal,
            missing_templates: missing.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdr::ehrs::{CheckRefusal, CompositionFinding};

    fn found(template: &str, outcome: Outcome) -> CompositionFinding {
        CompositionFinding {
            template_id: Some(template.to_owned()),
            outcome,
        }
    }

    #[test]
    fn a_missing_template_is_named_once_and_an_invalid_composition_counted() {
        let check = Check::from(ExtractCheck {
            refusal: None,
            compositions: vec![
                found("Invented.B.v1", Outcome::TemplateMissing),
                found("Invented.A.v1", Outcome::Valid),
                found("Invented.B.v1", Outcome::TemplateMissing),
                found("Invented.A.v1", Outcome::Invalid),
                found("Invented.A.v1", Outcome::NoData),
            ],
        });
        assert_eq!(check.compositions, 5);
        assert_eq!(check.missing_templates, ["Invented.B.v1"]);
        assert_eq!(check.invalid, 1);
        assert_eq!(check.unvalidated, 2);
        assert_eq!(check.refusal, None);
    }

    #[test]
    fn a_refusal_is_named_by_its_status() {
        let refused = |status| {
            Check::from(ExtractCheck {
                refusal: Some(CheckRefusal { status }),
                compositions: Vec::new(),
            })
            .refusal
        };
        assert_eq!(refused(400), Some(Refusal::Malformed));
        assert_eq!(refused(409), Some(Refusal::Held));
        assert_eq!(refused(422), Some(Refusal::Refused));
    }
}
