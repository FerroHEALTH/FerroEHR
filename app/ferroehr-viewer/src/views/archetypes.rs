// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype list's props: a page of the ADL 1.4 and ADL 2 archetypes
//! with each one's release, and the narrowing that chose them.
//!
//! No specification governs the page: our own design.

use serde::Serialize;

use crate::cdr::dashboard::Adl;
use crate::views::part::Part;
use crate::views::templates::Listing;

/// One archetype the CDR stores, a row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The archetype id.
    pub id: String,
    /// Its ADL release.
    pub adl: Adl,
}

/// What narrows the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// A part of the id, compared without case.
    pub term: Option<String>,
    /// One ADL release.
    pub adl: Option<Adl>,
}

impl Narrowing {
    /// The archetypes of both lists the narrowing keeps, ordered by id.
    #[must_use]
    pub fn keep(&self, adl14: Vec<String>, adl2: Vec<String>) -> Vec<Row> {
        let term = self.term.as_deref().map(str::to_lowercase);
        let of = |adl| move |id| Row { id, adl };
        let mut kept: Vec<Row> = adl14
            .into_iter()
            .map(of(Adl::Adl14))
            .chain(adl2.into_iter().map(of(Adl::Adl2)))
            .filter(|row| {
                term.as_deref()
                    .is_none_or(|term| row.id.to_lowercase().contains(term))
            })
            .filter(|row| self.adl.is_none_or(|adl| row.adl == adl))
            .collect();
        kept.sort_by(|left, right| left.id.cmp(&right.id).then(left.adl.cmp(&right.adl)));
        kept
    }
}

/// The archetype list's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Archetypes {
    /// The term the list is narrowed by.
    pub search: String,
    /// The ADL release it is narrowed to.
    pub adl: Option<Adl>,
    /// The page.
    pub listing: Part<Listing<Row>>,
}

#[cfg(test)]
mod tests {
    use super::{Adl, Narrowing, Row};

    fn kept(narrowing: &Narrowing) -> Vec<Row> {
        let read = |text| serde_json::from_str::<Vec<String>>(text).expect("a list of ids");
        narrowing.keep(
            read(include_str!(
                "../../tests/fixtures/cdr/archetypes-adl1.4.json"
            )),
            read(include_str!(
                "../../tests/fixtures/cdr/archetypes-adl2.json"
            )),
        )
    }

    #[test]
    fn both_lists_are_one_ordered_by_id() {
        let ids: Vec<(String, Adl)> = kept(&Narrowing::default())
            .into_iter()
            .map(|row| (row.id, row.adl))
            .collect();
        assert_eq!(
            ids,
            [
                (
                    String::from("openEHR-EHR-CLUSTER.anatomical_location.v1.0.0"),
                    Adl::Adl2
                ),
                (
                    String::from("openEHR-EHR-COMPOSITION.encounter.v1"),
                    Adl::Adl14
                ),
                (
                    String::from("openEHR-EHR-OBSERVATION.blood_pressure.v2"),
                    Adl::Adl14
                ),
                (String::from("openEHR-EHR-OBSERVATION.pulse.v2"), Adl::Adl14),
            ]
        );
    }

    #[test]
    fn a_term_matches_a_part_of_the_id_in_any_case() {
        for term in ["BLOOD_PRESSURE", "blood_pressure"] {
            let narrowing = Narrowing {
                term: Some(String::from(term)),
                ..Narrowing::default()
            };
            assert_eq!(kept(&narrowing).len(), 1, "{term}");
        }
    }

    #[test]
    fn the_facet_keeps_one_release() {
        let count = |adl| kept(&Narrowing { term: None, adl }).len();
        assert_eq!(count(Some(Adl::Adl2)), 1);
        assert_eq!(count(Some(Adl::Adl14)), 3);
        assert_eq!(count(None), 4);
    }
}
