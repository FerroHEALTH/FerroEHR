// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The predicates on the steps of an access-log path (QUERY
//! `master03-syntax.adoc` §Predicates; `AqlParser.g4`, `pathPredicate`), each a
//! condition on the item its step reaches ([`super::path::LogPath::predicates`]),
//! compared as the same comparison in `WHERE`.

use openehr_query::ast::{
    ArchetypePredicate, NodePredicate, ObjectPath, PathPart, PathPredicate, PathPredicateOperand,
    StandardPredicate,
};
use openehr_query::lexer::CompOp;

use super::path::Walk;
use super::{LogCondition, LogQueryError, LogValue, literal, parameter, primitive_leaf};
use crate::aql::analyze::resolve_node_name;
use crate::aql::ir::{NameConstraint, ParamValue};

/// The condition `predicate` puts on the item `item` reaches, the parameters
/// it names added to `params`.
///
/// # Errors
/// [`LogQueryError`] for an attribute the item's class does not declare, a
/// comparison of an object, and a form a log query does not take.
pub(super) fn condition(
    predicate: &PathPredicate,
    item: &Walk,
    params: &mut Vec<String>,
) -> Result<LogCondition, LogQueryError> {
    match predicate {
        PathPredicate::Standard(standard) => compared(standard, item, params),
        PathPredicate::Archetype(ArchetypePredicate::Hrid(id)) => node_id(string(id), item, params),
        PathPredicate::Archetype(ArchetypePredicate::Parameter(name)) => {
            node_id(parameter(name, params), item, params)
        }
        PathPredicate::Node(node) => of_node(node, item, params),
    }
}

/// [`condition`] of a node predicate.
fn of_node(
    predicate: &NodePredicate,
    item: &Walk,
    params: &mut Vec<String>,
) -> Result<LogCondition, LogQueryError> {
    let (id, name) = match predicate {
        NodePredicate::Code { code, name } => (code, name),
        NodePredicate::Archetype { hrid, name } => (hrid, name),
        NodePredicate::Parameter(name) => {
            return node_id(parameter(name, params), item, params);
        }
        NodePredicate::Standard(standard) => return compared(standard, item, params),
        NodePredicate::MatchesRegex { .. } => {
            return Err(LogQueryError::Unsupported(
                "regular expression in a predicate; compare with `=` and OR, or use LIKE in WHERE",
            ));
        }
        NodePredicate::And(left, right) => {
            return Ok(LogCondition::And(
                Box::new(of_node(left, item, params)?),
                Box::new(of_node(right, item, params)?),
            ));
        }
        NodePredicate::Or(left, right) => {
            return Ok(LogCondition::Or(
                Box::new(of_node(left, item, params)?),
                Box::new(of_node(right, item, params)?),
            ));
        }
    };
    let coded = node_id(string(id), item, params)?;
    let Some(name) = name else {
        return Ok(coded);
    };
    // NOTE: QUERY master03 §Node predicate, the name after a code is a shortcut of a comparison of
    // `name/value`, and a term code one of the name's code and its terminology.
    let equals = |path: &[&str], value: LogValue, params: &mut Vec<String>| {
        compare(&object_path(path), CompOp::Eq, value, item, params)
    };
    let named = match resolve_node_name(name) {
        NameConstraint::Value(text) => equals(&["name", "value"], string(&text), params)?,
        NameConstraint::Param(name) => {
            let value = parameter(&name, params);
            equals(&["name", "value"], value, params)?
        }
        NameConstraint::TermCode { terminology, code } => LogCondition::And(
            Box::new(equals(
                &["name", "defining_code", "code_string"],
                string(&code),
                params,
            )?),
            Box::new(equals(
                &["name", "defining_code", "terminology_id", "value"],
                string(&terminology),
                params,
            )?),
        ),
    };
    Ok(LogCondition::And(Box::new(coded), Box::new(named)))
}

/// The condition that the item has the archetype node id `value`, the shortcut
/// a code or an archetype id is (QUERY `master03-syntax.adoc` §Node predicate).
fn node_id(
    value: LogValue,
    item: &Walk,
    params: &mut Vec<String>,
) -> Result<LogCondition, LogQueryError> {
    let path = object_path(&["archetype_node_id"]);
    compare(&path, CompOp::Eq, value, item, params)
}

/// The condition a standard predicate is.
fn compared(
    predicate: &StandardPredicate,
    item: &Walk,
    params: &mut Vec<String>,
) -> Result<LogCondition, LogQueryError> {
    let value = match &predicate.operand {
        PathPredicateOperand::Primitive(primitive) => literal(primitive)?,
        PathPredicateOperand::Parameter(name) => parameter(name, params),
        PathPredicateOperand::Code(code) => string(code),
        PathPredicateOperand::Path(_) => {
            return Err(LogQueryError::Unsupported("comparison of two paths"));
        }
    };
    compare(&predicate.path, predicate.op, value, item, params)
}

/// `path op value`, `path` read from the item.
fn compare(
    path: &ObjectPath,
    op: CompOp,
    value: LogValue,
    item: &Walk,
    params: &mut Vec<String>,
) -> Result<LogCondition, LogQueryError> {
    let text: Vec<&str> = path.parts.iter().map(|part| part.name.as_str()).collect();
    let text = text.join("/");
    let path = item.clone().follow(&path.parts, params)?.path(text);
    Ok(LogCondition::Compare {
        path: primitive_leaf(path)?,
        op,
        value,
    })
}

/// The object path of the attributes `names`.
fn object_path(names: &[&str]) -> ObjectPath {
    ObjectPath {
        parts: names
            .iter()
            .map(|name| PathPart {
                name: (*name).to_owned(),
                predicate: None,
            })
            .collect(),
    }
}

/// The string `text` as a value to compare with.
fn string(text: &str) -> LogValue {
    LogValue::Literal(ParamValue::Str(text.to_owned()))
}
