// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, the patient-list row of its EHR, and the
//! summary's lists, each read on its own.

pub mod about;
pub mod event;
pub mod order;
pub mod reading;
pub mod result;

use std::fmt;

use serde::Serialize;

use crate::cdr::CdrError;
use crate::cdr::patients::Patient;
use crate::cdr::record::Entry;
use crate::views::part::Part;
use crate::views::patients::Row;
use crate::views::record::about::About;
use crate::views::record::order::Order;
use crate::views::record::reading::Reading;

/// What the head of every page of a record draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    /// The record's row of the patient list, or how its read failed.
    #[serde(flatten)]
    pub row: Part<Row>,
    /// Since when the record is archived, whole or in part. The lists of an
    /// archived record leave its archived content out, whatever they show.
    pub archived_at: Option<String>,
}

impl Header {
    /// The header of the row a read answered, archived since `archived_at`.
    #[must_use]
    pub fn of(row: Result<Patient, CdrError>, archived_at: Option<String>) -> Self {
        Self {
            row: Part::of("record", row, Row::from),
            archived_at,
        }
    }
}

/// A composition of the summary's recent list.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    /// The composition's version id.
    pub composition: Option<String>,
    /// Its name.
    pub name: Option<String>,
    /// The name of its composer.
    pub composer: Option<String>,
    /// When its context started.
    pub start: Option<String>,
}

impl fmt::Debug for Recent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recent").finish_non_exhaustive()
    }
}

impl From<Entry> for Recent {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            name: cells.next().flatten(),
            composer: cells.next().flatten(),
            start: cells.next().flatten(),
        }
    }
}

/// An entry of a summary's list: what it names and the details beside it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// What it names: a problem, a medication, a substance.
    pub title: Option<String>,
    /// The details the archetype records beside it, in the query's order.
    pub details: Vec<String>,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item").finish_non_exhaustive()
    }
}

impl From<Entry> for Item {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            title: cells.next().flatten(),
            details: cells.flatten().collect(),
        }
    }
}

/// A problem or diagnosis of the record (`PROBLEMS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The problem or diagnosis.
    pub name: Option<String>,
    /// The terminology of its code, when it is coded.
    pub terminology: Option<String>,
    /// Its code in that terminology.
    pub code: Option<String>,
    /// When it began.
    pub onset: Option<String>,
    /// Its severity.
    pub severity: Option<String>,
    /// The composer of the composition that records it.
    pub recorder: Option<String>,
    /// When it resolved; a problem without one is active.
    pub resolved: Option<String>,
}

impl fmt::Debug for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Problem").finish_non_exhaustive()
    }
}

impl From<Entry> for Problem {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            name: cells.next().flatten(),
            terminology: cells.next().flatten(),
            code: cells.next().flatten(),
            onset: cells.next().flatten(),
            severity: cells.next().flatten(),
            recorder: cells.next().flatten(),
            resolved: cells.next().flatten(),
        }
    }
}

/// The lists of the summary the record holds more of than were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cut {
    /// The problems and diagnoses.
    pub problems: bool,
    /// The medication orders.
    pub medication: bool,
    /// The allergies and intolerances.
    pub allergies: bool,
}

/// The summary of a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Which lists the record holds more of than they show.
    pub cut: Cut,
    /// The latest compositions.
    pub recent: Part<Vec<Recent>>,
    /// The problems and diagnoses.
    pub problems: Part<Vec<Problem>>,
    /// The medication orders.
    pub medication: Part<Vec<Order>>,
    /// The steps that end or halt an order they do not name.
    pub unnamed_steps: usize,
    /// The allergies and intolerances.
    pub allergies: Part<Vec<Item>>,
    /// The latest reading of each vital sign the record holds.
    pub vitals: Part<Vec<Reading>>,
}

/// Entries of an invented record.
#[cfg(test)]
mod sample {
    use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;

    use crate::cdr::record::Entry;

    /// A `PARTY_RELATED` named `name` whose relationship has the code `code`.
    pub(super) fn related(code: &str, text: &str, name: Option<&str>) -> PartyProxy {
        let name = name.map_or_else(String::new, |name| format!(r#""name":"{name}","#));
        openehr_its::json::from_canonical_json(&format!(
            r#"{{"_type":"PARTY_RELATED",{name}"relationship":{{"_type":"DV_CODED_TEXT",
            "value":"{text}","defining_code":{{"_type":"CODE_PHRASE","code_string":"{code}",
            "terminology_id":{{"_type":"TERMINOLOGY_ID","value":"openehr"}}}}}}}}"#
        ))
        .expect("a party")
    }

    /// The subject of the record.
    pub(super) fn patient() -> PartyProxy {
        openehr_its::json::from_canonical_json(r#"{"_type":"PARTY_SELF"}"#).expect("a party")
    }

    /// An entry about `subject` with `cells`, an empty one absent.
    pub(super) fn row(subject: PartyProxy, composition: &str, cells: &[&str]) -> Entry {
        Entry {
            composition: Some(composition.to_owned()),
            subject: Some(subject),
            cells: cells
                .iter()
                .map(|cell| Some((*cell).to_owned()).filter(|cell| !cell.is_empty()))
                .collect(),
        }
    }
}
