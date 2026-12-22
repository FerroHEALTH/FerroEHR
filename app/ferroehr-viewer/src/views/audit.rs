// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's props: a page of the CDR's audit records of a range of days,
//! each patient by name, date of birth, sex and the last characters of the
//! subject id, and the filters that chose them.
//!
//! A record names its patient by the subject's identifier, which can be a
//! national one. It never reaches the page: the handler reads the patient
//! list by it, and the page draws what the list answers.

use std::fmt;

use serde::Serialize;

use crate::cdr::audit::{Action, AuditEvent, Outcome};
use crate::cdr::patients::Patient;
use crate::views::part::Part;

/// The patient a record names, as the patient list answers the subject.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    /// The subject's name.
    pub name: Option<String>,
    /// The subject's date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
    /// The last characters of the subject id, the part the CDR leaves unmasked.
    pub subject_last: Option<String>,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

impl From<Patient> for Person {
    fn from(patient: Patient) -> Self {
        Self {
            name: patient.name,
            birth_date: patient.birth_date,
            sex: patient.sex,
            subject_last: patient
                .subject_id
                .map(|masked| masked.trim_start_matches('*').to_owned()),
        }
    }
}

/// Whom a record names as its patient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Subject {
    /// The record names no patient.
    None,
    /// The patient list holds the subject.
    Known {
        /// The patient.
        person: Person,
    },
    /// The patient list holds no EHR of the subject.
    Unlisted,
    /// The patient list could not be read for the subject.
    Unread,
}

/// One record of the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// `AuditEvent.recorded`, an instant.
    pub recorded: String,
    /// Who asked for the access.
    pub principal: Option<String>,
    /// The operation the record names.
    pub operation: Option<String>,
    /// `AuditEvent.action`.
    pub action: Option<Action>,
    /// `AuditEvent.outcome`.
    pub outcome: Option<Outcome>,
    /// The patient the record names.
    pub subject: Subject,
}

impl Row {
    /// The row of `event`, whose patient is `subject`.
    #[must_use]
    pub fn of(event: &AuditEvent, subject: Subject) -> Self {
        Self {
            recorded: event.recorded.clone(),
            principal: event.principal().map(str::to_owned),
            operation: event.operation().map(str::to_owned),
            action: event.action,
            outcome: event.outcome,
            subject,
        }
    }
}

/// A page of the trail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The records, as the CDR orders them.
    pub rows: Vec<Row>,
    /// The records of the day that match the filters.
    pub total: u64,
}

/// The filters and the page the trail shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Filters {
    /// The first day, `YYYY-MM-DD`, in the site's time zone.
    pub from: jiff::civil::Date,
    /// The last day, included.
    pub to: jiff::civil::Date,
    /// Only the records that did not succeed.
    pub failures: bool,
    /// Only the records of this action.
    pub action: Option<Action>,
    /// Only the records of this authenticated principal.
    pub principal: Option<String>,
    /// The zero-based page.
    pub page: u32,
    /// The records a page holds.
    pub size: u16,
}

/// The audit trail page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trail {
    /// What the page shows.
    pub filters: Filters,
    /// The page, or how its read failed.
    pub listing: Part<Listing>,
}
