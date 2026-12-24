// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Browsing a terminology: a search of its concepts by text, one concept with
//! its parents and children, and the list of value sets with their counts.
//!
//! The openEHR terminology is answered by the in-process bundle and every other
//! one by the terminology server, each read one call to it. The CDR keeps no
//! index, search or value map of its own. No openEHR specification governs
//! these reads or their shapes: our own design.

use serde::Serialize;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::list::Page;

use super::bundle;

/// The most concepts or value sets one page holds.
pub const MOST: u32 = 100;

/// The refusal of a `cursor` this service did not give.
pub(super) const CURSOR_REFUSED: &str = "`cursor` is not one a page of this list gave";

/// The concepts or value sets a page holds when the request names no size.
const USUAL: u32 = 25;

/// One concept a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundConcept {
    /// Its code.
    pub code: String,
    /// Its display text, absent when the terminology gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Whether the terminology says it is out of use; absent when it says
    /// nothing about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inactive: Option<bool>,
}

/// A page of the concepts a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConceptPage {
    /// The terminology searched.
    pub terminology_id: String,
    /// How many concepts match, absent when the server does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// How many matches stand before this page.
    pub offset: u64,
    /// The concepts, in the terminology's own order.
    pub concepts: Vec<FoundConcept>,
}

/// A concept next to another in the hierarchy of its terminology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Neighbour {
    /// Its code.
    pub code: String,
    /// Its text, absent when the server answered the code alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One more name of a concept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Designation {
    /// Its language, absent when the terminology names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// How the name is used, such as `Fully specified name`: the text of its
    /// use, or its code when the server sends no text.
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
    /// The name.
    pub text: String,
}

/// One concept with its other names, its parents and its children.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Concept {
    /// The terminology it is from.
    pub terminology_id: String,
    /// Its code.
    pub code: String,
    /// Its preferred display text, absent when the terminology gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Its other names.
    pub designations: Vec<Designation>,
    /// The concepts directly above it.
    pub parents: Vec<Neighbour>,
    /// The concepts directly below it.
    pub children: Vec<Neighbour>,
}

/// One value set of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListedValueSet {
    /// The id the value set routes take: its canonical URL on a terminology
    /// server.
    pub value_set_id: String,
    /// Its title, absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its version, absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its publication status, absent for the openEHR terminology's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// A page of value sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValueSetPage {
    /// How many value sets match, absent when the server does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// The value sets, in the server's own order.
    pub value_sets: Vec<ListedValueSet>,
    /// What the next page is asked with as `cursor`, absent on the last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// The size of the page `asked` names: [`USUAL`] when it names none.
///
/// # Errors
/// A precondition refusal (`400`) for a size of `0` or over [`MOST`].
fn size(asked: Option<u64>) -> Result<u32, ServiceError> {
    match asked {
        None => Ok(USUAL),
        Some(size) => u32::try_from(size)
            .ok()
            .filter(|size| (1..=MOST).contains(size))
            .ok_or_else(|| {
                ServiceError::precondition(format!("`fetch` must be from 1 to {MOST}, got {size}"))
            }),
    }
}

impl FerroEhrService {
    /// The concepts of `terminology_id` whose text matches `filter`: the
    /// openEHR bundle's own, else the terminology server's
    /// `ValueSet/$expand` over the whole code system.
    ///
    /// # Errors
    /// A precondition refusal for an empty `filter`, a page size outside
    /// `1..=`[`MOST`] or an offset FHIR cannot carry; `NotFound` for a
    /// terminology neither knows; a fault when the server fails.
    pub async fn search_concepts(
        &self,
        terminology_id: &str,
        filter: &str,
        page: Page,
    ) -> Result<ConceptPage, ServiceError> {
        let filter = filter.trim();
        if filter.is_empty() {
            return Err(ServiceError::precondition("`filter` must not be empty"));
        }
        let size = size(page.items_to_fetch)?;
        let offset = page.item_offset.unwrap_or_default();
        match self.terminology_server() {
            Some(server) if !bundle::has_terminology(terminology_id) => {
                server
                    .search_concepts(terminology_id, filter, offset, size)
                    .await
            }
            _ => bundle::search_concepts(terminology_id, filter, offset, size),
        }
    }

    /// The concept `code` of `terminology_id` with its names, parents and
    /// children: the openEHR bundle's own, which has no hierarchy, else the
    /// terminology server's `CodeSystem/$lookup`.
    ///
    /// # Errors
    /// `NotFound` for an unknown terminology or code; a fault when the server
    /// fails.
    pub async fn concept(&self, terminology_id: &str, code: &str) -> Result<Concept, ServiceError> {
        match self.terminology_server() {
            Some(server) if !bundle::has_terminology(terminology_id) => {
                server.concept(terminology_id, code).await
            }
            _ => bundle::concept(terminology_id, code),
        }
    }

    /// The value sets whose title starts with `title`, a page at a time: the
    /// groups and code sets of the openEHR bundle, else the terminology
    /// server's `ValueSet` search, whose own paging `cursor` continues.
    ///
    /// # Errors
    /// A precondition refusal for a page size outside `1..=`[`MOST`] or a
    /// `cursor` this service did not give; `NotFound` for a terminology no
    /// server is configured for; a fault when the server fails.
    pub async fn value_sets(
        &self,
        terminology_id: &str,
        title: Option<&str>,
        fetch: Option<u64>,
        cursor: Option<&str>,
    ) -> Result<ValueSetPage, ServiceError> {
        let size = size(fetch)?;
        let title = title.map(str::trim).filter(|title| !title.is_empty());
        match self.terminology_server() {
            Some(server) if !bundle::has_terminology(terminology_id) => {
                server.value_sets(title, size, cursor).await
            }
            _ => bundle::value_sets(terminology_id, title, size, cursor),
        }
    }

    /// How many codes the value set `value_set_id` holds: the openEHR
    /// bundle's own count, else the `total` of the terminology server's
    /// `ValueSet/$expand` with a `count` of `0`. `None` when the server does
    /// not say.
    ///
    /// # Errors
    /// `NotFound` for an unknown terminology or value set; a fault when the
    /// server fails.
    pub async fn value_set_count(
        &self,
        terminology_id: &str,
        value_set_id: &str,
    ) -> Result<Option<u64>, ServiceError> {
        match self.terminology_server() {
            Some(server) if !bundle::has_terminology(terminology_id) => {
                server.value_set_count(value_set_id).await
            }
            _ => bundle::value_set_count(terminology_id, value_set_id).map(Some),
        }
    }
}
