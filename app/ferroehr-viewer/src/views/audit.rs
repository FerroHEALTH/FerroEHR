// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's props: a page of the CDR's audit records of a range of days,
//! each patient by name, date of birth, sex and the last characters of the
//! subject id, and the filters that chose them.
//!
//! A record names its patient by the subject's identifier, which can be a
//! national one. It never reaches the page: the handler reads the patient
//! list by it, and the page draws what the list answers.

use serde::Serialize;
use uuid::Uuid;

use crate::cdr::audit::{Action, AuditEvent, Outcome};
use crate::views::part::Part;
use crate::views::patients::Subject;

/// One record of the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// `AuditEvent.id`, which the record's page is read by.
    pub id: Option<String>,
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
            id: event.id.clone(),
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

/// The patient a trail is narrowed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    /// The patient's record, which the page names the choice by.
    pub ehr_id: Uuid,
    /// The patient, as the patient list answers it.
    pub subject: Subject,
    /// How the record names them, which decides whether a trail of theirs
    /// alone can be read.
    pub naming: Naming,
}

/// How a record names its patient to a search of the audit trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Naming {
    /// By an identifier that finds this patient alone.
    Named,
    /// By no identifier.
    Nobody,
    /// By an identifier another patient has too, in namespaces the search
    /// cannot tell apart.
    Shared,
}

/// The audit trail page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trail {
    /// What the page shows.
    pub filters: Filters,
    /// The patient it is narrowed to, if any.
    pub patient: Option<Chosen>,
    /// The page, or how its read failed.
    pub listing: Part<Listing>,
}
