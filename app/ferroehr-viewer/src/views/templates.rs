// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template list's props: a page of the ADL 1.4 and ADL 2 templates
//! with each one's concept, release, archetypes, compositions and upload
//! time, and the narrowing that chose them.
//!
//! No specification governs the page: our own design.

use std::collections::BTreeSet;

use openehr_its::rest::generated::definition::TemplateMetadata;
use serde::{Deserialize, Serialize};

use crate::views::part::Part;
use crate::views::patients::Window;

/// The ADL release of a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Adl {
    /// ADL 1.4.
    #[serde(rename = "1.4")]
    Adl14,
    /// ADL 2.
    #[serde(rename = "2")]
    Adl2,
}

impl Adl {
    /// The release `text` names, `None` for any other text.
    #[must_use]
    pub fn of(text: &str) -> Option<Self> {
        match text {
            "1.4" => Some(Self::Adl14),
            "2" => Some(Self::Adl2),
            _ => None,
        }
    }
}

/// One template the CDR holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// Its id.
    pub id: String,
    /// Its concept.
    pub concept: String,
    /// Its ADL release.
    pub adl: Adl,
    /// When it was uploaded, as the CDR wrote it.
    pub uploaded: String,
}

impl Held {
    /// The templates of both lists, ordered by id.
    #[must_use]
    pub fn of(adl14: Vec<TemplateMetadata>, adl2: Vec<TemplateMetadata>) -> Vec<Self> {
        let mut held: Vec<Self> = adl14
            .into_iter()
            .map(|template| (Adl::Adl14, template))
            .chain(adl2.into_iter().map(|template| (Adl::Adl2, template)))
            .map(|(adl, template)| Self {
                id: template.template_id,
                concept: template.concept,
                adl,
                uploaded: template.created_timestamp,
            })
            .collect();
        held.sort_by(|left, right| left.id.cmp(&right.id).then(left.adl.cmp(&right.adl)));
        held
    }
}

/// What narrows the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// A part of the id or the concept, compared without case.
    pub term: Option<String>,
    /// One ADL release.
    pub adl: Option<Adl>,
    /// Only the templates a composition uses (`true`) or none uses (`false`).
    pub in_use: Option<bool>,
}

impl Narrowing {
    /// The templates of `held` the narrowing keeps, `in_use` naming the
    /// templates a composition uses.
    #[must_use]
    pub fn keep(&self, held: Vec<Held>, in_use: &BTreeSet<String>) -> Vec<Held> {
        let term = self.term.as_deref().map(str::to_lowercase);
        held.into_iter()
            .filter(|template| {
                term.as_deref().is_none_or(|term| {
                    template.id.to_lowercase().contains(term)
                        || template.concept.to_lowercase().contains(term)
                })
            })
            .filter(|template| self.adl.is_none_or(|adl| template.adl == adl))
            .filter(|template| {
                self.in_use
                    .is_none_or(|used| in_use.contains(&template.id) == used)
            })
            .collect()
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The template id.
    pub id: String,
    /// Its concept.
    pub concept: String,
    /// Its ADL release.
    pub adl: Adl,
    /// The archetypes it uses, `None` when the CDR did not answer.
    pub archetypes: Option<usize>,
    /// The compositions that use it, `None` when the CDR did not answer.
    pub compositions: Option<u64>,
    /// When it was uploaded.
    pub uploaded: String,
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing<R> {
    /// The page's rows.
    pub rows: Vec<R>,
    /// How many rows the narrowing keeps.
    pub total: u64,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
}

/// The page of `kept` in `window`.
#[must_use]
pub fn page<R>(kept: Vec<R>, window: Window) -> (Vec<R>, u64) {
    let total = u64::try_from(kept.len()).unwrap_or(u64::MAX);
    let skip = usize::try_from(window.index)
        .unwrap_or(usize::MAX)
        .saturating_mul(usize::from(window.size));
    (
        kept.into_iter()
            .skip(skip)
            .take(usize::from(window.size))
            .collect(),
        total,
    )
}

/// The template list's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Templates {
    /// The term the list is narrowed by.
    pub search: String,
    /// The ADL release it is narrowed to.
    pub adl: Option<Adl>,
    /// Whether it keeps the templates in use, or those not in use.
    pub in_use: Option<bool>,
    /// The page.
    pub listing: Part<Listing<Row>>,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use openehr_its::rest::generated::definition::TemplateList;

    use super::{Adl, Held, Narrowing, page};
    use crate::views::patients::Window;

    fn held() -> Vec<Held> {
        let adl14: TemplateList = serde_json::from_str(include_str!(
            "../../tests/fixtures/cdr/templates-adl1.4.json"
        ))
        .expect("an ADL 1.4 list");
        let adl2: TemplateList =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/templates-adl2.json"))
                .expect("an ADL 2 list");
        Held::of(adl14, adl2)
    }

    #[test]
    fn both_lists_are_one_ordered_by_id() {
        let ids: Vec<(String, Adl)> = held()
            .into_iter()
            .map(|template| (template.id, template.adl))
            .collect();
        assert_eq!(
            ids,
            [
                (String::from("Example laboratory report.v2"), Adl::Adl14),
                (String::from("Example medication list.v1"), Adl::Adl14),
                (String::from("Example vital signs.v1"), Adl::Adl14),
                (
                    String::from("openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0"),
                    Adl::Adl2
                ),
            ]
        );
    }

    #[test]
    fn a_term_matches_the_id_or_the_concept_in_any_case() {
        let narrowing = Narrowing {
            term: Some(String::from("VITAL")),
            ..Narrowing::default()
        };
        let kept = narrowing.keep(held(), &BTreeSet::new());
        assert_eq!(kept.len(), 1);
        let narrowing = Narrowing {
            term: Some(String::from("problem list")),
            ..Narrowing::default()
        };
        assert_eq!(narrowing.keep(held(), &BTreeSet::new()).len(), 1);
    }

    #[test]
    fn the_facets_keep_one_release_and_the_templates_in_use() {
        let in_use = BTreeSet::from([String::from("Example vital signs.v1")]);
        let adl2 = Narrowing {
            adl: Some(Adl::Adl2),
            ..Narrowing::default()
        };
        assert_eq!(adl2.keep(held(), &in_use).len(), 1);
        let used = Narrowing {
            in_use: Some(true),
            ..Narrowing::default()
        };
        assert_eq!(used.keep(held(), &in_use).len(), 1);
        let unused = Narrowing {
            in_use: Some(false),
            ..Narrowing::default()
        };
        assert_eq!(unused.keep(held(), &in_use).len(), 3);
    }

    #[test]
    fn a_page_holds_its_window_and_the_total() {
        let (rows, total) = page(held(), Window::new(Some(1), Some(10)));
        assert_eq!((rows.len(), total), (0, 4));
        let (rows, _) = page(held(), Window::new(Some(0), Some(10)));
        assert_eq!(rows.len(), 4);
    }
}
