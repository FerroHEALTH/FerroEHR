// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The props of the terminology pages: the look-up of a code or a text, a
//! concept's hierarchy with the subsumption test, and the value set list.
//!
//! No specification governs the pages: our own design.

use serde::Serialize;

use crate::cdr::terminology::{Concept, Found};
use crate::views::part::Part;

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Matches {
    /// The concepts of the page.
    pub rows: Vec<Found>,
    /// How many match, `None` when the terminology server does not say.
    pub total: Option<u64>,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
}

/// The look-up page's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookUp {
    /// The code system searched.
    pub system: String,
    /// The code or text sought, blank before the first search.
    pub term: String,
    /// What the search found, `None` before the first one.
    pub matches: Option<Part<Matches>>,
    /// The concept opened, `None` when none is.
    pub concept: Option<Part<Concept>>,
}

/// How two codes relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Relation {
    /// The two are one code.
    Same,
    /// The first lies below the second.
    Below,
    /// The first lies above the second.
    Above,
    /// Neither lies below the other.
    Neither,
}

/// The subsumption test and its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Test {
    /// The first code.
    pub a: String,
    /// The second code.
    pub b: String,
    /// How they relate.
    pub relation: Part<Relation>,
}

/// The hierarchy page's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hierarchy {
    /// The code system walked.
    pub system: String,
    /// The code opened, blank before one is.
    pub code: String,
    /// The concept opened, `None` before one is.
    pub concept: Option<Part<Concept>>,
    /// The test, `None` before the first one.
    pub test: Option<Test>,
}

/// One value set of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSetRow {
    /// Its id.
    pub id: String,
    /// Its title, `None` when it has none.
    pub title: Option<String>,
    /// Its version, `None` when it has none.
    pub version: Option<String>,
    /// How many codes it holds, `None` when the CDR does not answer it.
    pub codes: Option<u64>,
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSetRows {
    /// The value sets of the page.
    pub rows: Vec<ValueSetRow>,
    /// How many match, `None` when the terminology server does not say.
    pub total: Option<u64>,
    /// What asks for the next page, `None` on the last.
    pub cursor: Option<String>,
}

/// The value set list's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSets {
    /// Whether the list is the terminology server's, and else the openEHR
    /// terminology's own.
    pub server: bool,
    /// The text the titles start with, blank for every value set.
    pub title: String,
    /// Whether this is a later page than the first.
    pub later: bool,
    /// The page.
    pub listing: Part<ValueSetRows>,
}
