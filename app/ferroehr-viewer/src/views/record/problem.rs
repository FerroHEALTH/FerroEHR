// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A problem or diagnosis, and where the record says it stands.

use std::fmt;

use serde::Serialize;

use crate::cdr::filed::Heading;
use crate::cdr::lifecycle::Draft;
use crate::cdr::record::Entry;
use crate::views::record::about::About;
use crate::views::record::names;
use crate::views::record::writer::Writer;

/// Where a problem stands, by what the record says of it and nothing else.
///
/// The words are those of `openEHR-EHR-CLUSTER.problem_qualifier`. A problem
/// without a date of resolution is not called active for that: the archetype
/// gives an absent date no meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// It is said to be active or current, or to be in a phase that is not over.
    Active,
    /// It came back after an improvement.
    Relapsed,
    /// It is in remission, complete or partial.
    Remission,
    /// No end is recorded, and nothing says that it is active or past.
    Open,
    /// It is said to be past by its status, or by a heading coded so where no
    /// end is recorded.
    Past,
    /// It is said to be inactive: not completely resolved, less relevant now.
    Inactive,
    /// Its phase is resolved, or it has a date of resolution and no status.
    Resolved,
    /// The diagnosis was disproved.
    Refuted,
}

/// The codes of the qualifier that say a problem is still there: active, current,
/// resolving, not resolving and not in remission.
const CURRENT: [&str; 5] = ["at0026", "at0062", "at0085", "at0086", "at0092"];

impl Standing {
    /// Where a problem stands whose status holds `codes`, under `headings`,
    /// `ended` when it has a date of resolution or remission. Its own status
    /// outweighs that date, and the date a heading.
    fn of(codes: &[String], ended: bool, headings: &[Heading]) -> Self {
        let says = |code: &str| codes.iter().any(|said| said == code);
        if says("at0088") {
            Self::Refuted
        } else if says("at0084") {
            Self::Resolved
        } else if says("at0061") {
            Self::Past
        } else if says("at0097") {
            Self::Relapsed
        } else if ["at0090", "at0091"].into_iter().any(says) {
            Self::Remission
        } else if says("at0027") {
            Self::Inactive
        } else if CURRENT.into_iter().any(says) {
            Self::Active
        } else if ended {
            Self::Resolved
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
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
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
    pub recorder: Option<Writer>,
    /// When it resolved or went into remission.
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
        let (onset, severity, _composer, resolved) = (next(), next(), next(), next());
        let codes: Vec<String> = cells.flatten().collect();
        let headings = entry.headings;
        Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            draft: entry.draft,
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
            recorder: entry.composer.as_ref().map(Writer::from),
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
        let cases: [(&str, &[&str], &[bool], Standing); 19] = [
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
            ("2021", &[], &[], Standing::Resolved),
            ("2021", &["", "", "at0097"], &[], Standing::Relapsed),
            ("2021", &["", "at0026", "at0097"], &[], Standing::Relapsed),
            ("2021", &["", "at0026"], &[], Standing::Active),
            (
                "2021",
                &["", "", "", "", "at0090"],
                &[],
                Standing::Remission,
            ),
            (
                "",
                &["", "at0026", "", "", "at0091"],
                &[],
                Standing::Remission,
            ),
            ("2021", &["", "", "at0086"], &[], Standing::Active),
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
