// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored query pages' props: the list of every stored query by name
//! and one query with its versions.

use std::collections::BTreeMap;

use openehr_its::rest::generated::definition::StoredQuery;
use openehr_its::rest::stored_query::{QueryVersion, VersionPattern};
use serde::Serialize;

use crate::views::aql::parameters_of;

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
    /// The version a run at `version` reaches, the latest without one.
    #[must_use]
    pub fn reached(&self, version: Option<VersionPattern>) -> Option<&Revision> {
        self.versions.iter().find(|revision| {
            version.is_none_or(|pattern| {
                let held = revision.version.parse::<QueryVersion>();
                held.is_ok_and(|held| pattern.matches(&held))
            })
        })
    }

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
