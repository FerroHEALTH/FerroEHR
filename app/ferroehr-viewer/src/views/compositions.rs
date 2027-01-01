// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's composition list: a page of its compositions newest first,
//! the narrowing that chose them, and the templates and composers each
//! filter offers.

use std::fmt;

use serde::Serialize;

use crate::cdr::compositions::Listed;
use crate::cdr::lifecycle::Draft;
use crate::views::part::Part;
use crate::views::record::writer::Writer;

/// One composition of the page, as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The version id, `{uuid}::{system}::{version}`.
    pub uid: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The name.
    pub name: Option<String>,
    /// The template id.
    pub template: Option<String>,
    /// Who composed it.
    pub composer: Writer,
    /// When its context started, an RFC 3339 instant.
    pub start: Option<String>,
    /// When the version was committed, an RFC 3339 instant.
    pub committed: Option<String>,
    /// The version number the version id ends in.
    pub version: Option<u32>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// The version number the version id `uid` ends in.
// NOTE: openEHR BASE 1.2.0, OBJECT_VERSION_ID: the version tree id is the third `::` part; a
// uid of another form draws no version.
pub(crate) fn version_of(uid: &str) -> Option<u32> {
    uid.rsplit("::").next()?.split('.').next()?.parse().ok()
}

impl From<Listed> for Row {
    fn from(listed: Listed) -> Self {
        let version = listed.uid.as_deref().and_then(version_of);
        Self {
            uid: listed.uid,
            draft: listed.draft,
            name: listed.name,
            template: listed.template,
            composer: Writer::from(&listed.composer),
            start: listed.start,
            committed: listed.committed,
            version,
        }
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The compositions, newest first.
    pub rows: Vec<Row>,
    /// The compositions of the whole narrowed list.
    pub total: u64,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
}

/// The values each filter offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// The templates the record's compositions use.
    pub templates: Vec<String>,
    /// The composers of the record's compositions.
    pub composers: Vec<String>,
}

/// The composition list of a record.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compositions {
    /// The part of a name the list is narrowed by, empty for none.
    pub search: String,
    /// The templates picked, empty for every one.
    pub templates: Vec<String>,
    /// The composers picked, empty for every one.
    pub composers: Vec<String>,
    /// Whether what the patient composed is picked.
    pub patient: bool,
    /// The page.
    pub listing: Part<Listing>,
    /// The values each filter offers.
    pub options: Part<Options>,
}

impl fmt::Debug for Compositions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Compositions")
            .field("listing", &self.listing)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::Row;
    use crate::cdr::compositions::Listed;

    fn listed(uid: Option<&str>) -> Listed {
        Listed {
            uid: uid.map(str::to_owned),
            draft: None,
            name: None,
            template: None,
            composer: openehr_its::json::from_canonical_json(r#"{"_type":"PARTY_SELF"}"#)
                .expect("a party"),
            start: None,
            committed: None,
        }
    }

    #[test]
    fn a_row_reads_its_version_from_the_version_id() {
        let row = Row::from(listed(Some(
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::3",
        )));
        assert_eq!(row.version, Some(3));
    }

    #[test]
    fn a_branched_version_reads_its_trunk_number() {
        let row = Row::from(listed(Some(
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2.1.1",
        )));
        assert_eq!(row.version, Some(2));
    }

    #[test]
    fn a_uid_of_another_form_draws_no_version() {
        assert_eq!(Row::from(listed(Some("not a version id"))).version, None);
        assert_eq!(Row::from(listed(None)).version, None);
    }
}
