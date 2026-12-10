// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The function signatures of a BMM class (`BMM_CLASS.functions`, LANG
//! `p_bmm_function`); a function with no parameters is also a computed
//! attribute (AOM2 `master04.2` §Attribute Nodes).

#![expect(
    clippy::disallowed_types,
    reason = "dev tooling over JSON artifacts (vendored BMM bundles) — not the application (#1694)"
)]
use serde_json::{Map, Value};

use super::bmm::{BmmPropKind, parse_container_item, parse_type_def};

/// One `BMM_CLASS.functions` entry.
#[derive(Debug, Clone)]
pub(crate) struct BmmFunction {
    /// The function name, verbatim (`is_integral`).
    pub name: String,
    /// The formal `parameters` in declaration order; none makes the function
    /// a computed attribute.
    pub parameters: Vec<BmmParameter>,
    /// The `result` type in the shape of a property (`Single` or `Container`,
    /// with no cardinality), or `None` for a procedure.
    pub result: Option<BmmPropKind>,
    /// `is_nullable`: whether the result may be Void (default false).
    pub is_nullable: bool,
}

/// One formal parameter of a [`BmmFunction`] (`P_BMM_FUNCTION_PARAMETER`).
#[derive(Debug, Clone)]
pub(crate) struct BmmParameter {
    /// The parameter name, verbatim (`other`).
    pub name: String,
    /// The parameter type in the shape of a property.
    pub kind: BmmPropKind,
}

/// Parses a class node's `functions` into declaration-ordered
/// [`BmmFunction`]s.
pub(super) fn parse_functions(node: &Value) -> Vec<BmmFunction> {
    node.get("functions")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(name, f)| BmmFunction {
                    name: name.clone(),
                    parameters: f
                        .get("parameters")
                        .and_then(Value::as_object)
                        .map(parse_parameters)
                        .unwrap_or_default(),
                    result: f.get("result").map(parse_result_type),
                    is_nullable: f
                        .get("is_nullable")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The `parameters` of a function, in declaration order: a single parameter
/// (`P_BMM_SINGLE_FUNCTION_PARAMETER`, its `_OPEN` form) names its `type`, a
/// generic or container one (`P_BMM_GENERIC_FUNCTION_PARAMETER`,
/// `P_BMM_CONTAINER_FUNCTION_PARAMETER`) carries a `type_def`.
fn parse_parameters(parameters: &Map<String, Value>) -> Vec<BmmParameter> {
    parameters
        .iter()
        .map(|(name, p)| {
            let kind = match (p.get("_type").and_then(Value::as_str), p.get("type_def")) {
                (Some("P_BMM_CONTAINER_FUNCTION_PARAMETER"), Some(td)) => BmmPropKind::Container {
                    container_type: td
                        .get("container_type")
                        .and_then(Value::as_str)
                        .unwrap_or("List")
                        .to_string(),
                    item: parse_container_item(td),
                    cardinality: None,
                },
                (_, Some(td)) => BmmPropKind::Single(parse_type_def(td)),
                (_, None) => BmmPropKind::Single(parse_type_def(p)),
            };
            BmmParameter {
                name: name.clone(),
                kind,
            }
        })
        .collect()
}

/// A function `result` (`P_BMM_SIMPLE_TYPE`, `P_BMM_GENERIC_TYPE` or
/// `P_BMM_CONTAINER_TYPE`) in the shape of a property.
fn parse_result_type(result: &Value) -> BmmPropKind {
    if result.get("_type").and_then(Value::as_str) == Some("P_BMM_CONTAINER_TYPE") {
        BmmPropKind::Container {
            container_type: result
                .get("container_type")
                .and_then(Value::as_str)
                .unwrap_or("List")
                .to_string(),
            item: parse_container_item(result),
            cardinality: None,
        }
    } else {
        BmmPropKind::Single(parse_type_def(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::bmm::BmmType;

    #[test]
    fn a_function_keeps_its_parameters_result_and_nullability() {
        let node: Value = serde_json::from_str(
            r#"{"functions": {
                "is_integral": {"name": "is_integral",
                    "result": {"_type": "P_BMM_SIMPLE_TYPE", "type": "Boolean"}},
                "names": {"name": "names", "is_nullable": true,
                    "result": {"_type": "P_BMM_CONTAINER_TYPE", "container_type": "List", "type": "DV_TEXT"}},
                "add": {"name": "add",
                    "parameters": {"other": {"_type": "P_BMM_SINGLE_FUNCTION_PARAMETER", "name": "other", "type": "DV_QUANTITY"}},
                    "result": {"_type": "P_BMM_SIMPLE_TYPE", "type": "DV_QUANTITY"}},
                "meets": {"name": "meets",
                    "parameters": {
                        "a": {"_type": "P_BMM_GENERIC_FUNCTION_PARAMETER", "name": "a",
                            "type_def": {"root_type": "Interval", "generic_parameters": ["Ordered"]}},
                        "l": {"_type": "P_BMM_CONTAINER_FUNCTION_PARAMETER", "name": "l",
                            "type_def": {"container_type": "Set", "type": "Any"}},
                        "v": {"_type": "P_BMM_SINGLE_FUNCTION_PARAMETER_OPEN", "name": "v", "type": "T"}},
                    "result": {"_type": "P_BMM_SIMPLE_TYPE", "type": "Boolean"}}
            }}"#,
        )
        .expect("test JSON");
        let functions = parse_functions(&node);
        let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["is_integral", "names", "add", "meets"]);
        let [is_integral, list, add, meets] = functions.as_slice() else {
            panic!("four functions");
        };
        assert!(is_integral.parameters.is_empty());
        assert!(!is_integral.is_nullable);
        assert!(matches!(
            &is_integral.result,
            Some(BmmPropKind::Single(BmmType::Simple(t))) if t == "Boolean"
        ));
        assert!(list.is_nullable);
        assert!(matches!(
            &list.result,
            Some(BmmPropKind::Container { container_type, item: BmmType::Simple(t), cardinality: None })
                if container_type == "List" && t == "DV_TEXT"
        ));
        assert!(matches!(
            add.parameters.as_slice(),
            [BmmParameter { name, kind: BmmPropKind::Single(BmmType::Simple(t)) }]
                if name == "other" && t == "DV_QUANTITY"
        ));
        let [a, l, v] = meets.parameters.as_slice() else {
            panic!("three parameters");
        };
        assert!(matches!(
            &a.kind,
            BmmPropKind::Single(BmmType::Generic { root, params })
                if root == "Interval" && params == &[BmmType::Simple("Ordered".to_string())]
        ));
        assert!(matches!(
            &l.kind,
            BmmPropKind::Container { container_type, item: BmmType::Simple(t), cardinality: None }
                if container_type == "Set" && t == "Any"
        ));
        assert!(matches!(&v.kind, BmmPropKind::Single(BmmType::Simple(t)) if t == "T"));
        assert_eq!(
            [a.name.as_str(), l.name.as_str(), v.name.as_str()],
            ["a", "l", "v"]
        );
    }
}
