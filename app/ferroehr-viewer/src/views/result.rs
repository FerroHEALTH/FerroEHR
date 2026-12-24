// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One page of the rows a query answered, for the pages that run one.

use std::fmt;

use openehr_its::rest::generated::query::{ResultSet, ResultSetRow};
use serde::Serialize;

use crate::views::aql::Checked;

/// The rows a page of a run holds.
const PAGE_ROWS: u16 = 25;

/// Which rows of a query a run asks for and draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paging {
    /// The page, from zero.
    page: u32,
    /// The rows the page holds.
    size: u16,
    /// The `offset` and the `fetch` the run sends, if any.
    pub window: Option<(i64, i64)>,
}

impl Paging {
    /// Page `page` of a query, one row past it asked for too, which says that
    /// the CDR holds more.
    #[must_use]
    pub fn page(page: u32) -> Self {
        let size = i64::from(PAGE_ROWS);
        Self {
            page,
            size: PAGE_ROWS,
            window: Some((i64::from(page).saturating_mul(size), size + 1)),
        }
    }

    /// The one page of a query that carries its own window.
    #[must_use]
    pub const fn whole() -> Self {
        Self {
            page: 0,
            size: u16::MAX,
            window: None,
        }
    }
}

/// The rows a run answered.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    /// The column names, in order.
    pub columns: Vec<String>,
    /// The rows of this page, each a value per column.
    pub rows: Vec<ResultSetRow>,
    /// The page, from zero.
    pub page: u32,
    /// The rows a page holds.
    pub size: u16,
    /// Whether the CDR holds rows after this page.
    pub more: bool,
    /// The request the run sent, its method and path below the CDR's API.
    pub request: String,
    /// Whether the query carries its own `LIMIT` or `TOP`.
    pub windowed: bool,
    /// Whether the query has no `ORDER BY`, so that its pages can repeat or
    /// miss a row (AQL 1.1.0, `ORDER BY`).
    pub unordered: bool,
}

impl fmt::Debug for Ran {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ran")
            .field("columns", &self.columns.len())
            .field("rows", &self.rows.len())
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

impl Ran {
    /// The rows `paging` draws of `set`, the answer to `request`; `checked`
    /// is the query's text, when the page read it.
    #[must_use]
    pub fn of(set: ResultSet, paging: Paging, request: String, checked: Option<&Checked>) -> Self {
        let Paging { page, size, .. } = paging;
        let columns = set
            .columns
            .unwrap_or_default()
            .into_iter()
            .map(|column| column.name)
            .collect();
        let mut rows = set.rows;
        let more = rows.len() > usize::from(size);
        rows.truncate(usize::from(size));
        Self {
            columns,
            rows,
            page,
            size,
            more,
            request,
            windowed: checked.is_some_and(|checked| checked.windowed),
            unordered: checked.is_some_and(|checked| !checked.ordered),
        }
    }
}
