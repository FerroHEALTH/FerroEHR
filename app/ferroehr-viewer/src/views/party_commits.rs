// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's Contributions tab as the page draws it.
//!
//! It holds the changes the party and its members committed to compositions
//! over a period of days. No specification governs the page: our
//! own design.

use std::fmt;

use jiff::civil::Date;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::party_commits::Change;

/// One change, as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// When it was committed, an RFC 3339 instant.
    pub committed: String,
    /// The committer's name, when the audit names one.
    pub committer: Option<String>,
    /// The change type's rubric: creation, amendment, modification.
    pub change: String,
    /// The record the composition is in.
    pub ehr_id: Uuid,
    /// The version's id.
    pub uid: String,
    /// The composition's name.
    pub name: Option<String>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("change", &self.change)
            .finish_non_exhaustive()
    }
}

impl From<Change> for Row {
    fn from(change: Change) -> Self {
        Self {
            committed: change.committed,
            committer: change.committer,
            change: change.change,
            ehr_id: change.ehr_id,
            uid: change.uid,
            name: change.name,
        }
    }
}

/// The days the tab reads, both included, in the site's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Days {
    /// The first day.
    pub from: Date,
    /// The last day.
    pub to: Date,
}

/// A page of the changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeList {
    /// The changes, newest first.
    pub rows: Vec<Row>,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
    /// Whether the page is full, so another may follow: the page asks for no
    /// count.
    pub more: bool,
}

/// The Contributions tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Contributions {
    /// The days it reads.
    pub days: Days,
    /// The changes of those days.
    pub changes: crate::views::part::Part<ChangeList>,
}
