// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's contributions page props: the contributions of a window of
//! days, each with the versions it commits by name.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;

use crate::cdr::CdrError;
use crate::cdr::contributions::{Committed, Summary};
use crate::views::part::Part;

/// What one committed version is, as the page names it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "name")]
pub enum Committing {
    /// A composition, with its name when its version holds one.
    Composition(Option<String>),
    /// The `EHR_STATUS`.
    EhrStatus,
    /// The `EHR_ACCESS`.
    EhrAccess,
    /// The directory, a `FOLDER`.
    Directory,
    /// A versioned object of another type, named by that type.
    Other(String),
}

impl fmt::Debug for Committing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Composition(_) => "Composition",
            Self::EhrStatus => "EhrStatus",
            Self::EhrAccess => "EhrAccess",
            Self::Directory => "Directory",
            Self::Other(_) => "Other",
        })
    }
}

impl Committing {
    /// The version of `kind` (`OBJECT_REF.type`) `uid`, named from `names`.
    // NOTE: ITS-REST 1.1.0 EHR API, CONTRIBUTION: a version's reference names its versioned
    // object's type, which tells a composition from the status, the access and the directory.
    #[must_use]
    pub fn of(kind: &str, uid: &str, names: &BTreeMap<String, String>) -> Self {
        match kind {
            "VERSIONED_COMPOSITION" | "COMPOSITION" => Self::Composition(names.get(uid).cloned()),
            "VERSIONED_EHR_STATUS" | "EHR_STATUS" => Self::EhrStatus,
            "VERSIONED_EHR_ACCESS" | "EHR_ACCESS" => Self::EhrAccess,
            "VERSIONED_FOLDER" | "FOLDER" => Self::Directory,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// One contribution, as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The contribution's uid.
    pub uid: String,
    /// When it was committed, an RFC 3339 instant.
    pub committed: String,
    /// The committer's name.
    pub committer: Option<String>,
    /// Whether the record's own person committed it.
    pub by_person: bool,
    /// The change type of the contribution, or of its newest version when the
    /// contribution did not read.
    pub change: String,
    /// The versions it commits, or how their read failed.
    pub versions: Part<Vec<Committing>>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

impl Row {
    /// The row of `summary` with the versions its read answered, each named
    /// from `names`.
    #[must_use]
    pub fn of(
        summary: Summary,
        read: Result<Committed, CdrError>,
        names: &BTreeMap<String, String>,
    ) -> Self {
        let change = read.as_ref().map_or(summary.change, |committed| {
            committed.audit.change_type.value.clone()
        });
        let versions = Part::of("contribution", read, |committed| {
            committed
                .versions
                .iter()
                .map(|version| Committing::of(&version.kind, &version.id.value, names))
                .collect()
        });
        Self {
            uid: summary.uid,
            committed: summary.time_committed,
            committer: summary.committer,
            by_person: summary.by_person,
            change,
            versions,
        }
    }
}

/// The contributions of the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// The days the window reaches back.
    pub days: u16,
    /// The window's first instant, RFC 3339.
    pub from: String,
    /// The contributions in the window, newest first.
    pub rows: Vec<Row>,
    /// Whether the window holds more contributions than the page lists.
    pub capped: bool,
}
