// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dashboard's props, each read on its own: what the CDR holds, the
//! compositions committed on each of the last days, and the stored queries
//! by namespace. No patient appears on it.

use std::collections::BTreeMap;

use openehr_its::rest::generated::definition::{QueryList, TemplateList};
use serde::Serialize;

use crate::views::part::Part;

/// How many EHRs the CDR holds, and how many of them are new this week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ehrs {
    /// Every EHR.
    pub total: u64,
    /// The EHRs created in the last seven days.
    pub this_week: u64,
}

/// The operational templates the CDR holds, by format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Templates {
    /// Those of ADL 1.4.
    pub adl14: u64,
    /// Those of ADL 2.
    pub adl2: u64,
}

impl Templates {
    /// The counts of the two lists.
    #[must_use]
    pub fn of(adl14: &TemplateList, adl2: &TemplateList) -> Self {
        Self {
            adl14: count(adl14.len()),
            adl2: count(adl2.len()),
        }
    }
}

/// The compositions committed on one day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    /// The day, `YYYY-MM-DD`, in the site's time zone.
    pub day: String,
    /// The composition versions committed on it.
    pub committed: u64,
}

/// The stored queries under one namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Namespace {
    /// The namespace, the part of a qualified name before `::`, or `None`
    /// for the names that carry none.
    pub name: Option<String>,
    /// How many distinct stored queries it holds, each counted once
    /// whatever its versions.
    pub queries: u64,
}

/// The stored queries, by namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredQueries {
    /// How many distinct stored queries the CDR holds.
    pub total: u64,
    /// Each namespace with its count, the largest first.
    pub namespaces: Vec<Namespace>,
}

impl StoredQueries {
    /// The stored queries of `list`, each qualified name counted once
    /// (ITS-REST 1.1.0, `docs/query/Qualified_query_name.md`: a name is
    /// `{namespace}::{query-name}`).
    #[must_use]
    pub fn of(list: &QueryList) -> Self {
        let mut names: BTreeMap<String, Option<String>> = BTreeMap::new();
        for query in list {
            names.insert(
                query.name.to_string(),
                query.name.namespace().map(str::to_owned),
            );
        }
        let mut by_namespace: BTreeMap<Option<String>, u64> = BTreeMap::new();
        for namespace in names.values() {
            *by_namespace.entry(namespace.clone()).or_default() += 1;
        }
        let mut namespaces: Vec<Namespace> = by_namespace
            .into_iter()
            .map(|(name, queries)| Namespace { name, queries })
            .collect();
        namespaces.sort_by(|a, b| b.queries.cmp(&a.queries).then_with(|| a.name.cmp(&b.name)));
        Self {
            total: count(names.len()),
            namespaces,
        }
    }
}

/// The CDR as its public status document states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    /// The CDR's own word for its state, `UP` when it serves.
    pub status: String,
    /// The CDR's release.
    pub release: String,
    /// The ITS-REST release it implements.
    pub rest_api: String,
}

/// The dashboard page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    /// The EHRs.
    pub ehrs: Part<Ehrs>,
    /// Every composition the CDR holds.
    pub compositions: Part<u64>,
    /// The operational templates.
    pub templates: Part<Templates>,
    /// The stored queries by namespace.
    pub stored_queries: Part<StoredQueries>,
    /// The compositions committed on each of the last days, oldest first.
    pub committed: Part<Vec<Day>>,
    /// The CDR itself.
    pub server: Part<Server>,
}

/// A length as a count.
fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::StoredQueries;
    use openehr_its::rest::generated::definition::QueryList;

    #[test]
    fn each_stored_query_is_counted_once_under_its_namespace() {
        let list: QueryList = serde_json::from_str(
            r#"[
                {"name":"org.example::vitals","type":"AQL","version":"1.0.0","saved":"2026-12-01T10:00:00Z","q":"SELECT e/ehr_id/value FROM EHR e"},
                {"name":"org.example::vitals","type":"AQL","version":"1.1.0","saved":"2026-12-02T10:00:00Z","q":"SELECT e/ehr_id/value FROM EHR e"},
                {"name":"org.example::labs","type":"AQL","version":"1.0.0","saved":"2026-12-03T10:00:00Z","q":"SELECT e/ehr_id/value FROM EHR e"},
                {"name":"net.sample::census","type":"AQL","version":"1.0.0","saved":"2026-12-04T10:00:00Z","q":"SELECT e/ehr_id/value FROM EHR e"}
            ]"#,
        )
        .expect("an invented query list");
        let stored = StoredQueries::of(&list);
        assert_eq!(3, stored.total);
        let namespaces: Vec<(Option<&str>, u64)> = stored
            .namespaces
            .iter()
            .map(|namespace| (namespace.name.as_deref(), namespace.queries))
            .collect();
        assert_eq!(
            vec![(Some("org.example"), 2), (Some("net.sample"), 1)],
            namespaces
        );
    }
}
