// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Compositions tab of a template's page: a page of the compositions
//! committed against it, the patient of each, and what narrowed them.
//!
//! A patient's identifier reaches the page as its last characters only. No
//! specification governs the page: our own design.

use std::fmt;

use serde::Serialize;
use uuid::Uuid;

use crate::cdr::lifecycle::Draft;
use crate::cdr::patients::NameUnknown;
use crate::cdr::record_subject::RecordSubject;
use crate::cdr::template_compositions::Committed;
use crate::views::compositions::version_of;
use crate::views::part::Part;
use crate::views::record::writer::Writer;
use crate::views::templates::{self, Listing};

/// One composition of the page.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The record it is in.
    pub ehr_id: Uuid,
    /// The version id.
    pub uid: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The name.
    pub name: Option<String>,
    /// Who composed it.
    pub composer: Writer,
    /// When its context started, an RFC 3339 instant.
    pub start: Option<String>,
    /// The version number.
    pub version: Option<u32>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl From<Committed> for Row {
    fn from(committed: Committed) -> Self {
        Self {
            ehr_id: committed.ehr_id,
            version: committed.uid.as_deref().and_then(version_of),
            uid: committed.uid,
            draft: committed.draft,
            name: committed.name,
            composer: Writer::from(&committed.composer),
            start: committed.start,
        }
    }
}

/// The patient of a record on the page.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    /// The record.
    pub ehr_id: Uuid,
    /// The name.
    pub name: Option<String>,
    /// Why the CDR names nobody, when its `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The sex.
    pub sex: Option<String>,
    /// The last characters of the subject id.
    pub subject_last: Option<String>,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person").finish_non_exhaustive()
    }
}

impl From<RecordSubject> for Person {
    fn from(patient: RecordSubject) -> Self {
        Self {
            ehr_id: patient.ehr_id,
            name: patient.name,
            name_unknown: patient.name_unknown,
            birth_date: patient.birth_date,
            sex: patient.sex,
            subject_last: patient
                .subject_id
                .map(|masked| masked.trim_start_matches('*').to_owned()),
        }
    }
}

/// The tab.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateCompositions {
    /// The template's id.
    pub id: String,
    /// The header.
    pub header: Part<templates::Row>,
    /// The patient search, empty for none.
    pub search: String,
    /// Whether the search finds too many patients to list.
    pub too_many: bool,
    /// The days back the list keeps, `None` for every one.
    pub days: Option<u16>,
    /// The composers picked, empty for every one.
    pub composers: Vec<String>,
    /// Whether what the patients composed is picked.
    pub patient: bool,
    /// The page of compositions, newest first.
    pub listing: Part<Listing<Row>>,
    /// The patients of the page's records.
    pub patients: Part<Vec<Person>>,
    /// The composers the filter offers.
    pub options: Part<Vec<String>>,
    /// The compositions started today, over the whole list only.
    pub today: Option<u64>,
}

impl fmt::Debug for TemplateCompositions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TemplateCompositions")
            .field("id", &self.id)
            .field("days", &self.days)
            .finish_non_exhaustive()
    }
}
