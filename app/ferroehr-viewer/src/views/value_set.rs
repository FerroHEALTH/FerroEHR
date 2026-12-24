// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A value set's props: a page of its codes and the answer to the code the
//! user checks.
//!
//! No specification governs the page: our own design.

use serde::Serialize;

use crate::cdr::terminology::{Extract, Term};
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::templates::{Listing, page};

/// One code of the set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The code.
    pub code: String,
    /// Its display text, `None` when the terminology gives none.
    pub display: Option<String>,
    /// The code system it is from, `None` when the set's own terminology is it.
    pub system: Option<String>,
}

impl From<Term> for Row {
    fn from(term: Term) -> Self {
        Self {
            code: term.code,
            display: term.text,
            system: term.code_system,
        }
    }
}

/// The codes the CDR answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Codes {
    /// The version of the terminology, when the CDR knows it.
    pub version: Option<String>,
    /// The page of codes, in code order.
    pub listing: Listing<Row>,
}

impl Codes {
    /// The page of `extract` in `window`.
    #[must_use]
    pub fn of(extract: Extract, window: Window) -> Self {
        let kept: Vec<Row> = extract
            .terms
            .into_iter()
            .flat_map(std::collections::BTreeMap::into_values)
            .map(Row::from)
            .collect();
        let (rows, total) = page(kept, window);
        Self {
            version: extract.terminology_version,
            listing: Listing {
                rows,
                total,
                index: window.index,
                size: window.size,
            },
        }
    }
}

/// The code the user checks and the CDR's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// The code.
    pub code: String,
    /// Whether the set holds it.
    pub held: Part<bool>,
}

/// The value set page's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSetPage {
    /// The value set's id, a canonical URL on a terminology server.
    pub id: String,
    /// The terminology it is read from, the code system of a checked code.
    pub terminology: String,
    /// Its codes.
    pub codes: Part<Codes>,
    /// The code checked, `None` before the first check.
    pub check: Option<Check>,
}
