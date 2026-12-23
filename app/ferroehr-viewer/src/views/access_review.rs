// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log review's props: a page of the access log across the CDR,
//! each patient as the patient list answers them, the newest checkpoint and
//! the outcome of the chain's verification.
//!
//! No justification reason, credential subject or client address reaches the
//! page, as on a record's own access log.

use openehr_rm::draft::access_log::access_log::access_log_checkpoint::AccessLogCheckpoint;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::access_review::Verification;
use crate::views::access_log::{Coded, Ground, Listed};
use crate::views::part::Part;
use crate::views::patients::Subject;

/// One record of the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The entry or the tombstone.
    pub listed: Listed,
    /// The EHR the entry is about, the id its page is reached by.
    pub ehr_id: Option<Uuid>,
    /// The patient of that EHR.
    pub subject: Subject,
    /// The kind of each authorisation the decision relied on.
    pub authorisations: Vec<Coded>,
}

impl Row {
    /// The row of `record`, whose patient is `subject`.
    #[must_use]
    pub fn of(record: &AccessLogRecord, subject: Subject) -> Self {
        let authorisations = match record {
            AccessLogRecord::AccessLogEntry(entry) => entry
                .authorisations
                .iter()
                .flatten()
                .map(|authorisation| Coded::from(&authorisation.kind))
                .collect(),
            AccessLogRecord::AccessLogTombstone(_) => Vec::new(),
        };
        Self {
            listed: Listed::from(record),
            ehr_id: ehr_of(record),
            subject,
            authorisations,
        }
    }
}

/// The EHR `record` is about; a tombstone names none.
#[must_use]
pub fn ehr_of(record: &AccessLogRecord) -> Option<Uuid> {
    match record {
        // NOTE: our own design, an EHR id of FerroEHR is a UUID; an entry of any other has no page.
        AccessLogRecord::AccessLogEntry(entry) => entry.ehr_id.as_ref()?.value().parse().ok(),
        AccessLogRecord::AccessLogTombstone(_) => None,
    }
}

/// A page of the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The records, newest first.
    pub rows: Vec<Row>,
    /// The records the filters select.
    pub total: u64,
    /// Those of them an emergency admitted.
    pub emergency: u64,
    /// Those of them that were refused.
    pub refused: u64,
}

/// The days, the filters and the page the review shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Filters {
    /// The first day, `YYYY-MM-DD`, in the site's time zone.
    pub from: jiff::civil::Date,
    /// The last day, included.
    pub to: jiff::civil::Date,
    /// Only the refused accesses.
    pub refused: bool,
    /// Only the accesses this ground admitted.
    pub ground: Option<Ground>,
    /// The zero-based page.
    pub page: u32,
    /// The records a page holds.
    pub size: u16,
}

/// What the verification of the chain found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verified {
    /// Whether a checkpoint was there to verify against and nothing failed.
    pub intact: bool,
    /// When that checkpoint was sealed, `None` when the log has none.
    pub sealed: Option<String>,
}

impl From<Verification> for Verified {
    fn from(verification: Verification) -> Self {
        Self {
            intact: verification.intact,
            sealed: verification
                .checkpoint
                .map(|checkpoint| checkpoint.time_sealed),
        }
    }
}

/// A signed checkpoint of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sealed {
    /// The number of the last record it covers.
    pub sequence: i64,
    /// When it was signed.
    pub sealed: String,
}

impl From<AccessLogCheckpoint> for Sealed {
    fn from(checkpoint: AccessLogCheckpoint) -> Self {
        Self {
            sequence: checkpoint.sequence,
            sealed: checkpoint.time_sealed.value,
        }
    }
}

/// The access log review page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    /// What the page shows.
    pub filters: Filters,
    /// The page, or how its read failed.
    pub listing: Part<Listing>,
    /// The newest checkpoint, `None` when the log has none.
    pub checkpoint: Part<Option<Sealed>>,
    /// What the verification found, once the user asked for it.
    pub verified: Option<Part<Verified>>,
}
