// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a query names a version of a class expression by its `uid/value`, in
//! the predicate of the class (QUERY master03 §Standard predicate) or in `WHERE`.
//!
//! An `AND` names what one of its sides names, and an `OR` what both do, so every
//! row of the class that meets the condition is of a version the query names.

use std::collections::BTreeSet;

use openehr_query::ast::{
    CompareOperand, IdentifiedExpr, IdentifiedPath, MatchesOperand, NodePredicate, ObjectPath,
    PathPredicate, PathPredicateOperand, StandardPredicate, Terminal, ValueListItem, WhereExpr,
};
use openehr_query::lexer::CompOp;

/// Whether the predicate of a class names the version of its object.
pub(super) fn by_predicate(predicate: &PathPredicate) -> bool {
    match predicate {
        PathPredicate::Standard(test) => by_test(test),
        PathPredicate::Node(node) => by_node(node),
        PathPredicate::Archetype(_) => false,
    }
}

fn by_node(node: &NodePredicate) -> bool {
    match node {
        NodePredicate::And(a, b) => by_node(a) || by_node(b),
        NodePredicate::Or(a, b) => by_node(a) && by_node(b),
        NodePredicate::Standard(test) => by_test(test),
        NodePredicate::Code { .. }
        | NodePredicate::Archetype { .. }
        | NodePredicate::Parameter(_)
        | NodePredicate::MatchesRegex { .. } => false,
    }
}

fn by_test(test: &StandardPredicate) -> bool {
    test.op == CompOp::Eq
        && is_uid(&test.path)
        && matches!(
            test.operand,
            PathPredicateOperand::Primitive(_) | PathPredicateOperand::Parameter(_)
        )
}

/// The variables whose version the `WHERE` condition `filter` names.
pub(super) fn in_where(filter: &WhereExpr) -> BTreeSet<&str> {
    match filter {
        WhereExpr::And(a, b) => &in_where(a) | &in_where(b),
        WhereExpr::Or(a, b) => &in_where(a) & &in_where(b),
        WhereExpr::Not(_) => BTreeSet::new(),
        WhereExpr::Identified(test, _) => by_condition(test).into_iter().collect(),
    }
}

fn by_condition(test: &IdentifiedExpr) -> Option<&str> {
    match test {
        IdentifiedExpr::Compare {
            lhs: CompareOperand::Path(path),
            op: CompOp::Eq,
            rhs: Terminal::Primitive(_) | Terminal::Parameter(_),
        } => uid_of(path),
        IdentifiedExpr::Matches {
            path,
            operand: MatchesOperand::ValueList(items),
        } if !items
            .iter()
            .any(|item| matches!(item, ValueListItem::Terminology(_))) =>
        {
            uid_of(path)
        }
        _ => None,
    }
}

/// The variable `path` reads the `uid/value` of.
fn uid_of(path: &IdentifiedPath) -> Option<&str> {
    let uid = path.predicate.is_none() && path.path.as_ref().is_some_and(is_uid);
    uid.then_some(path.root.as_str())
}

fn is_uid(path: &ObjectPath) -> bool {
    matches!(path.parts.as_slice(), [uid, value]
        if uid.name == "uid" && value.name == "value"
            && uid.predicate.is_none() && value.predicate.is_none())
}
