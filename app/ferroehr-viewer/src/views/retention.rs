// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The retention page's props: the register's periods and the EHRs whose
//! period has run, each patient by name, date of birth, sex and the last
//! characters of the subject id.

use serde::Serialize;
use uuid::Uuid;

use crate::cdr::retention::{Anchor, Declared, DueRow};
use crate::views::part::Part;
use crate::views::patients::Subject;

/// One period of the register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// The ISO 3166-1 alpha-2 jurisdiction.
    pub jurisdiction: String,
    /// The content kind the period applies to.
    pub kind: String,
    /// The category the period is keyed on, if any: an EHDS priority category
    /// by its code, a national one as the register's `<system>|<code>`.
    pub category: Option<String>,
    /// The registered origin the period is keyed on, if any.
    pub origin: Option<String>,
    /// The period, as the CDR renders it.
    pub period: String,
    /// What the period is counted from.
    pub anchor: Anchor,
    /// The legal citation the period rests on.
    pub source: String,
}

/// The code system of the EHDS priority categories, as the CDR's register
/// names it (HL7 Europe, `EEHRxFDocumentPriorityCategoryCS`), with the bar
/// before the code.
const PRIORITY: &str =
    "http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs|";

/// The category `token` as the page writes it: without the system that every
/// priority category shares.
fn category(token: String) -> String {
    match token.strip_prefix(PRIORITY) {
        Some(code) => code.to_owned(),
        None => token,
    }
}

impl From<Declared> for Rule {
    fn from(period: Declared) -> Self {
        Self {
            jurisdiction: period.jurisdiction,
            kind: period.kind,
            category: period.category.map(category),
            origin: period.origin,
            period: period.period,
            anchor: period.anchor,
            source: period.source,
        }
    }
}

/// One period of an EHR that has run. An EHR has a row for each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DueRecord {
    /// The EHR, for the link to its record.
    pub ehr_id: Uuid,
    /// The patient.
    pub subject: Subject,
    /// When the period ran out.
    pub due_at: String,
    /// The content kind of the period.
    pub kind: String,
    /// The legal citation of the period.
    pub source: String,
    /// The objects due.
    pub objects_due: u64,
    /// The objects a per-object hold exempts.
    pub objects_held: u64,
    /// The EHDS priority category the period is keyed on, as the register
    /// names it.
    pub category: Option<String>,
    /// The registered origin the period is keyed on.
    pub origin: Option<String>,
}

impl DueRecord {
    /// The row of `due`, whose patient is `subject`.
    #[must_use]
    pub fn of(due: DueRow, subject: Subject) -> Self {
        Self {
            ehr_id: due.ehr_id,
            subject,
            due_at: due.due_at,
            kind: due.kind,
            source: due.source,
            objects_due: due.objects_due,
            objects_held: due.objects_held,
            category: due.category.map(category),
            origin: due.origin,
        }
    }
}

/// The due list as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DueList {
    /// The rows, oldest first.
    pub rows: Vec<DueRecord>,
    /// Whether the CDR holds more than the page read.
    pub more: bool,
}

/// The retention page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retention {
    /// The register.
    pub rules: Part<Vec<Rule>>,
    /// What is due for disposal.
    pub due: Part<DueList>,
}
