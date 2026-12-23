// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, the patient-list row of its EHR, and the
//! summary's lists, each read on its own.

use std::fmt;

use serde::Serialize;

use crate::cdr::record::{Entry, Vital};
use crate::views::part::Part;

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

/// A medication order of the record (`MEDICATION`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The medication ordered.
    pub medication: Option<String>,
    /// The dose and timing as written.
    pub directions: Option<String>,
    /// The route.
    pub route: Option<String>,
    /// When the order starts.
    pub start: Option<String>,
    /// When the order stops; an order without one, or with one still ahead, is active.
    pub stop: Option<String>,
    /// The composer of the composition that orders it.
    pub prescriber: Option<String>,
}

impl fmt::Debug for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Order").finish_non_exhaustive()
    }
}

impl From<Entry> for Order {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            medication: cells.next().flatten(),
            directions: cells.next().flatten(),
            route: cells.next().flatten(),
            start: cells.next().flatten(),
            stop: cells.next().flatten(),
            prescriber: cells.next().flatten(),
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
    /// The allergies and intolerances.
    pub allergies: Part<Vec<Item>>,
    /// The latest reading of each vital sign the record holds.
    pub vitals: Part<Vec<Reading>>,
}

/// The latest reading of a vital sign (`VITALS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    /// The vital sign.
    pub vital: Vital,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The time of its event.
    pub time: Option<String>,
    /// Its value: a magnitude, or the text of a coded value.
    pub value: Option<String>,
    /// The normal status the value carries (`H`, `L` and the rest of the
    /// openEHR normal statuses).
    pub status: Option<String>,
    /// The units of the value.
    pub units: Option<String>,
    /// The diastolic value of a blood pressure.
    pub second: Option<String>,
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reading")
            .field("vital", &self.vital)
            .finish_non_exhaustive()
    }
}

impl Reading {
    /// The reading of `vital` in `entry`, a row of its query.
    #[must_use]
    pub fn of(vital: Vital, entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            vital,
            composition: entry.composition,
            time: cells.next().flatten(),
            value: cells.next().flatten(),
            status: cells.next().flatten(),
            units: cells.next().flatten(),
            second: cells.next().flatten(),
        }
    }
}

/// A laboratory result for one analyte (`RESULTS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analyte {
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The test the analyte belongs to.
    pub test: Option<String>,
    /// The analyte's name.
    pub name: Option<String>,
    /// Its magnitude.
    pub value: Option<String>,
    /// The units of the magnitude.
    pub units: Option<String>,
    /// The normal status the value carries.
    pub status: Option<String>,
    /// The lower end of the normal range the value carries.
    pub low: Option<String>,
    /// The upper end of that normal range.
    pub high: Option<String>,
    /// The laboratory's reference range text.
    pub guidance: Option<String>,
    /// The time of the result's event.
    pub time: Option<String>,
    /// The receiving laboratory.
    pub laboratory: Option<String>,
}

impl fmt::Debug for Analyte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Analyte").finish_non_exhaustive()
    }
}

impl From<Entry> for Analyte {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            test: cells.next().flatten(),
            name: cells.next().flatten(),
            value: cells.next().flatten(),
            units: cells.next().flatten(),
            status: cells.next().flatten(),
            low: cells.next().flatten(),
            high: cells.next().flatten(),
            guidance: cells.next().flatten(),
            time: cells.next().flatten(),
            laboratory: cells.next().flatten(),
        }
    }
}
