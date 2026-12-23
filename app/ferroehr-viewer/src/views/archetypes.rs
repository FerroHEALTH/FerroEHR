// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype list's props: a page of the ADL 1.4 and ADL 2 archetypes
//! with each one's concept, release, templates, lifecycle state and upload
//! time, and the narrowing that chose them.
//!
//! No specification governs the page: our own design.

use serde::Serialize;

use crate::cdr::archetypes::Summary;
use crate::cdr::dashboard::Adl;
use crate::views::part::Part;
use crate::views::templates::Listing;

/// One archetype the CDR stores, a row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The archetype id.
    pub id: String,
    /// The text of its concept code, `None` when its terminology has none.
    pub concept: Option<String>,
    /// Its ADL release.
    pub adl: Adl,
    /// How many templates use it.
    pub templates: usize,
    /// Its `RESOURCE_DESCRIPTION.lifecycle_state`, `None` without a
    /// description.
    pub lifecycle: Option<String>,
    /// When it was uploaded, as the CDR wrote it.
    pub uploaded: String,
}

impl Row {
    /// The row of `summary`, an archetype of `adl`.
    #[must_use]
    pub fn of(adl: Adl, summary: Summary) -> Self {
        Self {
            id: summary.archetype_id,
            concept: summary.concept,
            adl,
            templates: summary.templates.len(),
            lifecycle: summary.lifecycle_state,
            uploaded: summary.created_timestamp,
        }
    }
}

/// What narrows the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// A part of the id or the concept, compared without case.
    pub term: Option<String>,
    /// One ADL release.
    pub adl: Option<Adl>,
    /// Only the archetypes a template uses (`true`) or none uses (`false`).
    pub in_use: Option<bool>,
}

impl Narrowing {
    /// The archetypes of both lists the narrowing keeps, ordered by id.
    #[must_use]
    pub fn keep(&self, adl14: Vec<Summary>, adl2: Vec<Summary>) -> Vec<Row> {
        let term = self.term.as_deref().map(str::to_lowercase);
        let matches = |text: &str| {
            term.as_deref()
                .is_none_or(|term| text.to_lowercase().contains(term))
        };
        let mut kept: Vec<Row> = adl14
            .into_iter()
            .map(|summary| Row::of(Adl::Adl14, summary))
            .chain(adl2.into_iter().map(|summary| Row::of(Adl::Adl2, summary)))
            .filter(|row| matches(&row.id) || row.concept.as_deref().is_some_and(matches))
            .filter(|row| self.adl.is_none_or(|adl| row.adl == adl))
            .filter(|row| self.in_use.is_none_or(|used| (row.templates > 0) == used))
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
    /// Whether it keeps the archetypes in use, or those not in use.
    pub in_use: Option<bool>,
    /// The page.
    pub listing: Part<Listing<Row>>,
}

#[cfg(test)]
mod tests {
    use super::{Adl, Narrowing, Row, Summary};

    fn kept(narrowing: &Narrowing) -> Vec<Row> {
        let read = |text| serde_json::from_str::<Vec<Summary>>(text).expect("a summary list");
        narrowing.keep(
            read(include_str!(
                "../../tests/fixtures/cdr/archetype-summaries-adl1.4.json"
            )),
            read(include_str!(
                "../../tests/fixtures/cdr/archetype-summaries-adl2.json"
            )),
        )
    }

    #[test]
    fn both_lists_are_one_ordered_by_id() {
        let ids: Vec<(String, Adl, usize)> = kept(&Narrowing::default())
            .into_iter()
            .map(|row| (row.id, row.adl, row.templates))
            .collect();
        assert_eq!(
            ids,
            [
                (
                    String::from("openEHR-EHR-CLUSTER.anatomical_location.v1.0.0"),
                    Adl::Adl2,
                    0
                ),
                (
                    String::from("openEHR-EHR-COMPOSITION.encounter.v1"),
                    Adl::Adl14,
                    1
                ),
                (
                    String::from("openEHR-EHR-OBSERVATION.blood_pressure.v2"),
                    Adl::Adl14,
                    2
                ),
                (
                    String::from("openEHR-EHR-OBSERVATION.pulse.v2"),
                    Adl::Adl14,
                    1
                ),
            ]
        );
    }

    #[test]
    fn a_term_matches_the_id_or_the_concept_in_any_case() {
        for term in ["BLOOD_PRESSURE", "blood pressure"] {
            let narrowing = Narrowing {
                term: Some(String::from(term)),
                ..Narrowing::default()
            };
            assert_eq!(kept(&narrowing).len(), 1, "{term}");
        }
    }

    #[test]
    fn the_facets_keep_one_release_and_the_archetypes_in_use() {
        let count = |adl, in_use| {
            kept(&Narrowing {
                term: None,
                adl,
                in_use,
            })
            .len()
        };
        assert_eq!(count(Some(Adl::Adl2), None), 1);
        assert_eq!(count(None, Some(true)), 3);
        assert_eq!(count(None, Some(false)), 1);
        assert_eq!(count(Some(Adl::Adl14), Some(false)), 0);
    }
}
