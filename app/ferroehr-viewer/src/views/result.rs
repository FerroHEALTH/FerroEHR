// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One page of the rows a query answered, for the pages that run one.

use std::fmt;

use openehr_its::rest::generated::query::{ResultSet, ResultSetRow};
use serde::Serialize;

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
    /// Page `page` of `size` rows of `set`, which the run asked for one row
    /// more of, so a row past the page says the CDR holds more.
    #[must_use]
    pub fn of(set: ResultSet, page: u32, size: u16, request: String) -> Self {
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
        }
    }
}
