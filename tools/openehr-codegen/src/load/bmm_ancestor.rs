// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The generic ancestors of a BMM class (LANG `p_bmm_class` `ancestor_defs`):
//! each ancestor bound with arguments, as `CONTEXT_VALUE<TT>`.

#![expect(
    clippy::disallowed_types,
    reason = "dev tooling over JSON artifacts (vendored BMM bundles) — not the application (#1694)"
)]
use super::bmm::{BmmType, parse_type_def};
use serde_json::Value;
use std::collections::BTreeMap;

/// Reads `node`'s `ancestor_defs` (an object keyed by signature, or a list):
/// each ancestor's name joins `ancestors` when absent, and each generic
/// ancestor's arguments are returned by ancestor name, positionally.
pub(super) fn parse_ancestor_defs(
    node: &Value,
    ancestors: &mut Vec<String>,
) -> BTreeMap<String, Vec<BmmType>> {
    let defs: Vec<&Value> = match node.get("ancestor_defs") {
        Some(Value::Object(m)) => m.values().collect(),
        Some(Value::Array(a)) => a.iter().collect(),
        _ => Vec::new(),
    };
    let mut bindings = BTreeMap::new();
    for def in defs {
        let (root, params) = match parse_type_def(def) {
            BmmType::Generic { root, params } => (root, params),
            BmmType::Simple(name) => (name, Vec::new()),
        };
        if !ancestors.contains(&root) {
            ancestors.push(root.clone());
        }
        if !params.is_empty() {
            bindings.insert(root, params);
        }
    }
    bindings
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::load::bmm::{BmmSchema, BmmType};

    /// Two classes: `PARENT<T>` with `value: T`, and `CHILD<TT>` binding it as
    /// `PARENT<TT>` through `ancestor_defs`.
    pub(crate) const GENERIC_ANCESTOR: &str = r#"{
        "schema_name": "x",
        "rm_release": "1.0.0",
        "bmm_version": "2.4",
        "packages": { "p": { "name": "p", "classes": ["PARENT", "CHILD"] } },
        "class_definitions": {
            "PARENT": {
                "name": "PARENT",
                "is_abstract": true,
                "generic_parameter_defs": { "T": { "name": "T" } },
                "properties": {
                    "value": { "_type": "P_BMM_SINGLE_PROPERTY", "name": "value", "type": "T", "is_mandatory": true }
                }
            },
            "CHILD": {
                "name": "CHILD",
                "ancestor_defs": {
                    "PARENT<TT>": { "_type": "P_BMM_GENERIC_TYPE", "root_type": "PARENT", "generic_parameters": ["TT"] }
                },
                "generic_parameter_defs": { "TT": { "name": "TT" } }
            }
        }
    }"#;

    #[test]
    fn ancestor_defs_add_the_ancestor_and_its_binding() {
        let s = BmmSchema::parse_json(GENERIC_ANCESTOR).unwrap();
        let child = &s.classes["CHILD"];
        assert_eq!(child.ancestors, vec!["PARENT"]);
        assert_eq!(
            child.ancestor_bindings.get("PARENT").map(Vec::as_slice),
            Some(&[BmmType::Simple("TT".into())][..])
        );
        assert!(s.classes["PARENT"].ancestor_bindings.is_empty());
    }
}
