// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, whom it is about, and the
//! summary's lists, each read on its own.

pub mod about;
pub mod event;
pub mod order;
pub mod problem;
pub mod reading;
pub mod result;
pub mod stated;
pub mod writer;

use std::fmt;

use serde::Serialize;

use crate::cdr::drafts::OverFinished;
use crate::cdr::filed::Heading;
use crate::cdr::lifecycle::Draft;
use crate::cdr::record::Entry;
use crate::views::part::Part;
use crate::views::record::about::About;
use crate::views::record::order::Order;
use crate::views::record::problem::Problem;
use crate::views::record::reading::Reading;
use crate::views::record::stated::Stated;
use crate::views::record::writer::Writer;

/// A composition of the summary's recent list.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    /// The composition's version id.
    pub composition: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// Its name.
    pub name: Option<String>,
    /// Who composed it.
    pub composer: Option<Writer>,
    /// When its context started.
    pub start: Option<String>,
    /// When the version was committed.
    pub committed: Option<String>,
}

impl fmt::Debug for Recent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recent").finish_non_exhaustive()
    }
}

impl From<Entry> for Recent {
    fn from(entry: Entry) -> Self {
        // The composer's own cell is empty: [`Entry::of`] took the party out of it.
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            draft: entry.draft,
            name: cells.next().flatten(),
            composer: entry.composer.as_ref().map(Writer::from),
            start: cells.nth(1).flatten(),
            committed: cells.next().flatten(),
        }
    }
}

/// The names of `headings` a page writes beside an entry: a heading without
/// one says nothing.
fn names(headings: Option<Vec<Heading>>) -> Option<Vec<String>> {
    headings.map(|headings| {
        headings
            .into_iter()
            .map(|heading| heading.name)
            .filter(|name| !name.is_empty())
            .collect()
    })
}

/// What an allergy's status says of it
/// (`openEHR-EHR-EVALUATION.adverse_reaction_risk` in either version, `at0063`,
/// and `at0130` of version 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Certainty {
    /// Version 2 of the archetype: it has not been objectively verified.
    Unconfirmed,
    /// A low level of certainty.
    Suspected,
    /// A reasonable level of certainty.
    Likely,
    /// A high level of certainty.
    Confirmed,
    /// It is no longer an active risk.
    Resolved,
    /// It was disproved.
    Refuted,
}

impl Certainty {
    /// What the code `status` says in an entry of the archetype `id`, whose
    /// versions give `at0064` another meaning, and `activity` beside it.
    fn of(id: Option<&str>, status: Option<&str>, activity: Option<&str>) -> Option<Self> {
        let second = id.and_then(|id| id.split('.').nth(2)) == Some("v2");
        match status {
            Some("at0066") => Some(Self::Refuted),
            _ if activity == Some("at0132") => Some(Self::Resolved),
            Some("at0127") => Some(Self::Suspected),
            Some("at0064") if second => Some(Self::Unconfirmed),
            Some("at0064") => Some(Self::Likely),
            Some("at0065") => Some(Self::Confirmed),
            Some("at0067") => Some(Self::Resolved),
            _ => None,
        }
    }
}

/// An allergy or intolerance: what it names and the details beside it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The substance.
    pub title: Option<String>,
    /// The manifestation of a reaction, and a status that is no code of the
    /// archetype.
    pub details: Vec<String>,
    /// What its status says.
    pub certainty: Option<Certainty>,
    /// When the context of its composition started.
    pub start: Option<String>,
    /// When that version was committed.
    pub committed: Option<String>,
    /// The names of the sections around it, `None` when they are not known.
    pub sections: Option<Vec<String>>,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item").finish_non_exhaustive()
    }
}

impl From<Entry> for Item {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        let mut next = || cells.next().flatten();
        let (title, reaction) = (next(), next());
        let (code, status) = (next(), next());
        let (event, id, activity) = (next(), next(), next());
        let (start, committed) = (next(), next());
        let certainty = Certainty::of(id.as_deref(), code.as_deref(), activity.as_deref());
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            draft: entry.draft,
            title,
            details: [
                reaction.or(event),
                status.filter(|_text| certainty.is_none()),
            ]
            .into_iter()
            .flatten()
            .collect(),
            certainty,
            start,
            committed,
            sections: names(entry.headings),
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
    /// The statements that something is not there or not known.
    pub stated: bool,
}

/// A draft that stands over a finished version, with the way to both.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unfinished {
    /// The draft's version id.
    pub composition: String,
    /// Its name.
    pub name: Option<String>,
    /// Its state.
    pub draft: Draft,
    /// The version id of the latest finished version.
    pub finished: String,
    /// The number of that version.
    pub number: Option<u32>,
}

impl fmt::Debug for Unfinished {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unfinished").finish_non_exhaustive()
    }
}

impl From<OverFinished> for Unfinished {
    fn from(row: OverFinished) -> Self {
        Self {
            composition: row.uid.to_string(),
            name: row.name,
            draft: row.draft,
            number: row.finished.number(),
            finished: row.finished.to_string(),
        }
    }
}

/// The summary of a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Which lists the record holds more of than they show.
    pub cut: Cut,
    /// How many compositions the user may read.
    pub total: Part<u64>,
    /// The drafts that stand over a finished version.
    pub drafts: Part<Vec<Unfinished>>,
    /// Whether the record holds more drafts than were read.
    pub more_drafts: bool,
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
    /// The statements that something is not there or not known.
    pub stated: Part<Stated>,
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
            draft: None,
            subject: Some(subject),
            composer: None,
            cells: cells
                .iter()
                .map(|cell| Some((*cell).to_owned()).filter(|cell| !cell.is_empty()))
                .collect(),
            headings: None,
        }
    }
}
