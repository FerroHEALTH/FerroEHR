// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a record states is not there or not known, in its authors' words.
//!
//! The words are never replaced by a phrase of the page: an exclusion of
//! adverse reactions can read "No known environmental allergies", which says
//! less than "no known allergies".

use std::fmt;

use serde::Serialize;

use crate::cdr::lifecycle::Draft;
use crate::cdr::record::{Entries, Entry};
use crate::views::record::about::About;
use crate::views::record::names;

/// The archetype of a statement that excludes a whole kind of entry.
const EXCLUSION: &str = "openEHR-EHR-EVALUATION.exclusion_global.v1";

/// The code an [`EXCLUSION`] of adverse reactions has as the name of `at0002`.
const ADVERSE_REACTIONS: &str = "at0007";

/// One statement of a record.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statement {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// What it says, as its author wrote it.
    pub words: Option<String>,
    /// The comment on it, or the reasons for the absence.
    pub details: Vec<String>,
    /// When the context of its composition started.
    pub start: Option<String>,
    /// When that version was committed.
    pub committed: Option<String>,
    /// The names of the sections around it, `None` when they are not known.
    pub sections: Option<Vec<String>>,
}

impl fmt::Debug for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Statement").finish_non_exhaustive()
    }
}

/// The statements the summary shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stated {
    /// Those that exclude adverse reactions, newest first.
    pub allergies: Vec<Statement>,
    /// Those that information is not available, newest first, whatever it is
    /// about: their archetype has no code for it.
    pub unavailable: Vec<Statement>,
    /// Whether the record holds more statements than were read.
    pub more: bool,
}

impl From<Entries> for Stated {
    /// Sorts the rows of [`STATED`](crate::cdr::filed::STATED), and leaves out
    /// an exclusion of anything but adverse reactions.
    fn from(list: Entries) -> Self {
        let (mut allergies, mut unavailable) = (Vec::new(), Vec::new());
        for entry in list.rows {
            let mut cells = entry.cells.iter().map(Option::as_deref);
            let (archetype, excluded) = (cells.next().flatten(), cells.next().flatten());
            if archetype != Some(EXCLUSION) {
                add(&mut unavailable, Statement::from(entry));
            } else if excluded == Some(ADVERSE_REACTIONS) {
                allergies.push(Statement::from(entry));
            }
        }
        Self {
            allergies,
            unavailable,
            more: list.more,
        }
    }
}

/// Adds `statement` to `list`. AQL answers a row for each reason of an absence,
/// so a row that differs from the last in its reason alone adds that reason.
fn add(list: &mut Vec<Statement>, mut statement: Statement) {
    let reasons = std::mem::take(&mut statement.details);
    if let Some(last) = list.last_mut() {
        let told = std::mem::take(&mut last.details);
        let same = *last == statement && !reasons.is_empty() && !told.is_empty();
        last.details = told;
        if same {
            last.details.extend(reasons);
            return;
        }
    }
    statement.details = reasons;
    list.push(statement);
}

impl From<Entry> for Statement {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter().skip(2);
        let mut next = || cells.next().flatten();
        let (words, comment, reason) = (next(), next(), next());
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            draft: entry.draft,
            words,
            details: [comment, reason].into_iter().flatten().collect(),
            start: next(),
            committed: next(),
            sections: names(entry.headings),
        }
    }
}
