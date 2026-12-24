// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A problem or diagnosis, and where the record says it stands.

use std::fmt;

use serde::Serialize;

use crate::cdr::filed::Heading;
use crate::cdr::record::Entry;
use crate::views::record::about::About;
use crate::views::record::names;

/// Where a problem stands, by what the record says of it and nothing else.
///
/// The words are those of `openEHR-EHR-CLUSTER.problem_qualifier`. A problem
/// without a date of resolution is not called active for that: the archetype
/// gives an absent date no meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// It is said to be active or current.
    Active,
    /// No end is recorded, and nothing says that it is active or past.
    Open,
    /// It is said to be past, by its status or by a heading coded so, and no
    /// end is recorded.
    Past,
    /// It is said to be inactive: not completely resolved, less relevant now.
    Inactive,
    /// It has a date of resolution, or its phase is resolved.
    Resolved,
    /// The diagnosis was disproved.
    Refuted,
}

impl Standing {
    /// Where a problem stands whose status holds `codes`, under `headings`,
    /// `ended` when it has a date of resolution. Its own status outweighs a
    /// heading.
    fn of(codes: &[String], ended: bool, headings: &[Heading]) -> Self {
        let says = |code: &str| codes.iter().any(|said| said == code);
        if says("at0088") {
            Self::Refuted
        } else if ended || says("at0084") {
            Self::Resolved
        } else if says("at0061") {
            Self::Past
        } else if says("at0027") {
            Self::Inactive
        } else if says("at0026") || says("at0062") {
            Self::Active
        } else if headings.iter().any(|heading| heading.past) {
            Self::Past
        } else {
            Self::Open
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
    /// When it resolved.
    pub resolved: Option<String>,
    /// Where it stands.
    pub standing: Standing,
    /// The names of the sections around it, `None` when they are not known.
    pub sections: Option<Vec<String>>,
}

impl fmt::Debug for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Problem").finish_non_exhaustive()
    }
}

impl From<Entry> for Problem {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        let mut next = || cells.next().flatten();
        let (name, terminology, code) = (next(), next(), next());
        let (onset, severity, recorder, resolved) = (next(), next(), next(), next());
        let codes: Vec<String> = cells.flatten().collect();
        let headings = entry.headings;
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            standing: Standing::of(
                &codes,
                resolved.is_some(),
                headings.as_deref().unwrap_or_default(),
            ),
            sections: names(headings),
            name,
            terminology,
            code,
            onset,
            severity,
            recorder,
            resolved,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::record::sample::{patient, row};

    /// A problem with a date of resolution, its status codes, and headings of
    /// which `past` says whether each is coded so.
    fn standing(resolved: &str, codes: &[&str], past: &[bool]) -> Standing {
        let mut cells = vec!["Asthma", "", "", "", "", "Dr Example", resolved];
        cells.extend_from_slice(codes);
        let mut entry = row(patient(), "a::x::1", &cells);
        entry.headings = Some(
            past.iter()
                .map(|past| Heading {
                    name: String::from("Past History of Illnesses"),
                    past: *past,
                })
                .collect(),
        );
        Problem::from(entry).standing
    }

    #[test]
    fn a_problem_stands_where_the_record_says() {
        let cases: [(&str, &[&str], &[bool], Standing); 12] = [
            ("", &[], &[], Standing::Open),
            ("", &[], &[false], Standing::Open),
            ("", &[], &[true], Standing::Past),
            ("", &[], &[false, true], Standing::Past),
            ("2021", &[], &[true], Standing::Resolved),
            ("", &["at0061"], &[], Standing::Past),
            ("", &["", "at0026"], &[true], Standing::Active),
            ("", &["at0062"], &[], Standing::Active),
            ("", &["at0062", "at0027"], &[], Standing::Inactive),
            ("", &["", "at0026", "at0084"], &[], Standing::Resolved),
            ("2021", &["", "", "", "at0088"], &[], Standing::Refuted),
            ("", &["", "", "", "", "at0061"], &[], Standing::Past),
        ];
        for (resolved, codes, past, expected) in cases {
            assert_eq!(
                standing(resolved, codes, past),
                expected,
                "{resolved:?} {codes:?} {past:?}"
            );
        }
    }

    #[test]
    fn a_problem_whose_headings_are_not_known_says_so() {
        let entry = row(patient(), "a::x::1", &["Asthma"]);
        assert_eq!(Problem::from(entry).sections, None);
    }
}
