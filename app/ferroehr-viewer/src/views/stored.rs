// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored query pages' props: the list of every stored query by name,
//! one query with its versions, and the result of a run.

use std::collections::BTreeMap;
use std::fmt;

use openehr_its::rest::generated::definition::StoredQuery;
use openehr_its::rest::generated::query::{ResultSet, ResultSetRow};
use serde::Serialize;

use crate::cdr::stored::parameters_of;

/// One stored query of the list: its name and its latest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    /// The qualified name, `[{namespace}::]{query-name}`.
    pub qualified: String,
    /// The namespace, when the name has one.
    pub namespace: Option<String>,
    /// The query name without its namespace.
    pub name: String,
    /// The latest version.
    pub version: String,
    /// How many versions the CDR holds.
    pub versions: usize,
    /// The `$` parameters of the latest version, without their `$`.
    pub parameters: Vec<String>,
    /// When the latest version was saved, as the CDR wrote it.
    pub saved: String,
}

/// Every stored query by name, namespaces in order and names in order
/// within each, from the versions the CDR listed.
#[must_use]
pub fn listed(versions: Vec<StoredQuery>) -> Vec<Listed> {
    let mut by_name: BTreeMap<String, Vec<StoredQuery>> = BTreeMap::new();
    for query in versions {
        by_name
            .entry(query.name.to_string().to_ascii_lowercase())
            .or_default()
            .push(query);
    }
    by_name
        .into_values()
        .filter_map(|mut versions| {
            versions.sort_by_key(|query| std::cmp::Reverse(query.version));
            let count = versions.len();
            let latest = versions.into_iter().next()?;
            Some(Listed {
                qualified: latest.name.to_string(),
                namespace: latest.name.namespace().map(str::to_owned),
                name: latest.name.name().to_owned(),
                version: latest.version.to_string(),
                versions: count,
                parameters: parameters_of(&latest.q),
                saved: latest.saved,
            })
        })
        .collect()
}

/// One version of a stored query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    /// The version, `major.minor.patch`.
    pub version: String,
    /// When it was saved, as the CDR wrote it.
    pub saved: String,
    /// Its AQL text.
    pub aql: String,
    /// Its `$` parameters, without their `$`.
    pub parameters: Vec<String>,
}

/// One stored query with every version the CDR holds, highest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    /// The qualified name, `[{namespace}::]{query-name}`.
    pub qualified: String,
    /// The query name without its namespace.
    pub name: String,
    /// The query type, `AQL`.
    pub kind: String,
    /// The versions, highest first; never empty.
    pub versions: Vec<Revision>,
}

impl Detail {
    /// The query whose versions are `versions`, highest first; `None` when
    /// the CDR holds none.
    #[must_use]
    pub fn of(versions: Vec<StoredQuery>) -> Option<Self> {
        let first = versions.first()?;
        let (qualified, name, kind) = (
            first.name.to_string(),
            first.name.name().to_owned(),
            first.r#type.clone(),
        );
        Some(Self {
            qualified,
            name,
            kind,
            versions: versions
                .into_iter()
                .map(|query| Revision {
                    version: query.version.to_string(),
                    saved: query.saved,
                    parameters: parameters_of(&query.q),
                    aql: query.q,
                })
                .collect(),
        })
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
