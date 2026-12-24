// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Settings page's view of the CDR's configuration: one section per
//! top-level table, each setting under its dotted key with its value written
//! out, in the order the keys sort.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::cdr::settings::Setting;

/// One setting: its dotted key below its section and its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The key, dotted below the section.
    pub key: String,
    /// The value as text, or none when unset.
    pub value: Option<String>,
}

/// One section of the configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// The section's table name.
    pub name: String,
    /// Its settings.
    pub entries: Vec<Entry>,
}

/// The sections of `tree`; a top-level value outside any table is listed
/// under a section of its own name.
#[must_use]
pub fn sections(tree: BTreeMap<String, Setting>) -> Vec<Section> {
    tree.into_iter()
        .map(|(name, setting)| {
            let mut entries = Vec::new();
            match setting {
                Setting::Table(table) => flatten("", table, &mut entries),
                value => entries.push(Entry {
                    key: name.clone(),
                    value: written(&value),
                }),
            }
            Section { name, entries }
        })
        .collect()
}

/// Appends every leaf of `table` below `prefix` to `entries`.
fn flatten(prefix: &str, table: BTreeMap<String, Setting>, entries: &mut Vec<Entry>) {
    for (key, setting) in table {
        let key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        match setting {
            Setting::Table(table) if !table.is_empty() => flatten(&key, table, entries),
            value => entries.push(Entry {
                value: written(&value),
                key,
            }),
        }
    }
}

/// A leaf written out: a list joined by commas, a table that is empty as
/// none.
fn written(setting: &Setting) -> Option<String> {
    match setting {
        Setting::Text(text) => Some(text.clone()),
        Setting::Number(number) => Some(number.to_string()),
        Setting::Flag(flag) => Some(flag.to_string()),
        Setting::List(items) => Some(
            items
                .iter()
                .filter_map(written)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Setting::Table(_) | Setting::Unset => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_section_lists_its_settings_by_dotted_key() {
        let tree: BTreeMap<String, Setting> = serde_json::from_str(
            r#"{
                "db": { "url": "postgres://***@db:5432/ferroehr", "max_connections": 20 },
                "server": { "tls": { "enabled": true }, "cors": ["a", "b"], "proxy": null }
            }"#,
        )
        .expect("a tree");
        let sections = sections(tree);
        let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["db", "server"]);
        let server = sections.get(1).expect("the server section");
        assert_eq!(
            server.entries,
            vec![
                Entry {
                    key: "cors".to_owned(),
                    value: Some("a, b".to_owned())
                },
                Entry {
                    key: "proxy".to_owned(),
                    value: None
                },
                Entry {
                    key: "tls.enabled".to_owned(),
                    value: Some("true".to_owned())
                },
            ]
        );
    }
}
