// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, the patient-list row of its EHR, and the
//! summary's lists, each read on its own.

use std::fmt;

use serde::Serialize;

use crate::cdr::record::Entry;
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

/// The summary of a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// The latest compositions.
    pub recent: Part<Vec<Recent>>,
    /// The problems and diagnoses.
    pub problems: Part<Vec<Problem>>,
    /// The medication orders.
    pub medication: Part<Vec<Order>>,
    /// The allergies and intolerances.
    pub allergies: Part<Vec<Item>>,
}
