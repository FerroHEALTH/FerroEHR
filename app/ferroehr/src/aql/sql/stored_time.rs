// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The comparisons of a plan with a commit time or the creation time of an
//! EHR, made exact for a time finer than the store keeps
//! ([`crate::stored_time`]).
//!
//! They are rewritten in the plan, before any clause of the statement is
//! built, so every way a comparison is lowered reads the same one. A time in
//! the content of a record is left as it is: it may be finer than a
//! microsecond itself, and both sides are read alike.

use std::borrow::Cow;

use openehr_query::lexer::CompOp;

use super::partner::temporal_kinds;
use crate::aql::compared::Compared;
use crate::aql::ir::{
    Bind, EhrConstraint, EhrField, Expr, Operand, ParamValue, Params, PathTarget, QueryIr, Source,
    TypedLit, VersionField, VersionScope,
};
use crate::stored_time::comparison;

/// `ir` with each such comparison exact, borrowed when it compares no finer
/// time.
pub(super) fn exact<'q>(ir: &'q QueryIr, params: &Params) -> Cow<'q, QueryIr> {
    let filter = ir.filter.as_ref().and_then(|filter| expr(filter, params));
    let sources: Vec<(usize, Source)> = ir
        .sources
        .iter()
        .enumerate()
        .filter_map(|(at, operand)| Some((at, source(operand, params)?)))
        .collect();
    if filter.is_none() && sources.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut rewritten = ir.clone();
    if filter.is_some() {
        rewritten.filter = filter;
    }
    for (at, operand) in sources {
        if let Some(slot) = rewritten.sources.get_mut(at) {
            *slot = operand;
        }
    }
    Cow::Owned(rewritten)
}

/// `stored op text` made exact, for a date/time `text` finer than the store
/// keeps.
fn finer(op: CompOp, text: &str) -> Option<(CompOp, TypedLit)> {
    temporal_kinds(text)?;
    comparison(op, text).map(|(op, text)| (op, TypedLit::Temporal(text)))
}

/// [`finer`] of the parameter `name`.
fn finer_param(op: CompOp, name: &str, params: &Params) -> Option<(CompOp, TypedLit)> {
    match params.get(name)? {
        ParamValue::Str(text) => finer(op, text),
        _ => None,
    }
}

/// [`finer`] of a literal.
fn finer_literal(op: CompOp, literal: &TypedLit) -> Option<(CompOp, TypedLit)> {
    match literal {
        TypedLit::String(text) | TypedLit::Temporal(text) => finer(op, text),
        _ => None,
    }
}

/// [`finer`] of a bound value.
fn finer_bind(op: CompOp, value: &Bind, params: &Params) -> Option<(CompOp, Bind)> {
    let (op, literal) = match value {
        Bind::Literal(literal) => finer_literal(op, literal)?,
        Bind::Param(name) => finer_param(op, name, params)?,
    };
    Some((op, Bind::Literal(literal)))
}

/// Whether `path` is a time the server stored.
fn is_stored_time(path: &PathTarget) -> bool {
    matches!(
        path,
        PathTarget::Version {
            field: VersionField::TimeCommitted,
            ..
        } | PathTarget::Ehr {
            field: EhrField::TimeCreated,
            ..
        }
    )
}

/// `operand` with its predicates exact; `None` when none changes.
fn source(operand: &Source, params: &Params) -> Option<Source> {
    match operand {
        Source::Ehr(ehr) => {
            let constraint = ehr_constraint(&ehr.constraint, params)?;
            let mut ehr = ehr.clone();
            ehr.constraint = constraint;
            Some(Source::Ehr(ehr))
        }
        Source::Rm(rm) => {
            let scope = scope(&rm.scope, params)?;
            let mut rm = rm.clone();
            rm.scope = scope;
            Some(Source::Rm(rm))
        }
        Source::Version(version) => {
            let scope = scope(&version.scope, params)?;
            let mut version = version.clone();
            version.scope = scope;
            Some(Source::Version(version))
        }
    }
}

/// `constraint` with its predicates exact, those of its `OR` groups too;
/// `None` when none changes.
fn ehr_constraint(constraint: &EhrConstraint, params: &Params) -> Option<EhrConstraint> {
    let mut changed: Option<EhrConstraint> = None;
    for (at, predicate) in constraint.predicates.iter().enumerate() {
        if predicate.field == EhrField::TimeCreated
            && let Some(bind) = predicate.value.bind()
            && let Some((op, value)) = finer_bind(predicate.op, bind, params)
            && let Some(slot) = changed
                .get_or_insert_with(|| constraint.clone())
                .predicates
                .get_mut(at)
        {
            slot.op = op;
            slot.value = Compared::Value(value);
        }
    }
    for (at, group) in constraint.any_of.iter().enumerate() {
        for (member, inner) in group.iter().enumerate() {
            if let Some(exact) = ehr_constraint(inner, params)
                && let Some(slot) = changed
                    .get_or_insert_with(|| constraint.clone())
                    .any_of
                    .get_mut(at)
                    .and_then(|group| group.get_mut(member))
            {
                *slot = exact;
            }
        }
    }
    changed
}

/// `scope` with its predicate exact; `None` when it does not change.
fn scope(scope: &VersionScope, params: &Params) -> Option<VersionScope> {
    let VersionScope::Predicate(predicate) = scope else {
        return None;
    };
    if predicate.field != VersionField::TimeCommitted {
        return None;
    }
    let (op, value) = finer_bind(predicate.op, predicate.value.bind()?, params)?;
    let mut predicate = predicate.clone();
    predicate.op = op;
    predicate.value = Compared::Value(value);
    Some(VersionScope::Predicate(predicate))
}

/// `condition` with its comparisons exact; `None` when none changes.
fn expr(condition: &Expr, params: &Params) -> Option<Expr> {
    let pair = |a: &Expr, b: &Expr| match (expr(a, params), expr(b, params)) {
        (None, None) => None,
        (left, right) => Some((
            Box::new(left.unwrap_or_else(|| a.clone())),
            Box::new(right.unwrap_or_else(|| b.clone())),
        )),
    };
    match condition {
        Expr::Compare {
            lhs: lhs @ Operand::Path(path),
            op,
            rhs,
            coercion,
        } if is_stored_time(path) => {
            let (op, literal) = match rhs {
                Operand::Literal(literal) => finer_literal(*op, literal)?,
                Operand::Param(name) => finer_param(*op, name, params)?,
                Operand::Path(_) | Operand::Function { .. } => return None,
            };
            Some(Expr::Compare {
                lhs: lhs.clone(),
                op,
                rhs: Operand::Literal(literal),
                coercion: *coercion,
            })
        }
        Expr::Matches {
            path,
            values,
            coercion,
        } if is_stored_time(path) => {
            // No stored time equals a finer one, so such a member is a time none has.
            let members: Vec<Option<Bind>> = values
                .iter()
                .map(|value| finer_bind(CompOp::Eq, value, params).map(|(_, never)| never))
                .collect();
            members.iter().any(Option::is_some).then(|| Expr::Matches {
                path: path.clone(),
                values: values
                    .iter()
                    .zip(members)
                    .map(|(value, never)| never.unwrap_or_else(|| value.clone()))
                    .collect(),
                coercion: *coercion,
            })
        }
        Expr::And(a, b) => pair(a, b).map(|(a, b)| Expr::And(a, b)),
        Expr::Or(a, b) => pair(a, b).map(|(a, b)| Expr::Or(a, b)),
        Expr::Not(inner) => expr(inner, params).map(|inner| Expr::Not(Box::new(inner))),
        Expr::Compare { .. }
        | Expr::Matches { .. }
        | Expr::Exists(_)
        | Expr::Const(_)
        | Expr::Like { .. } => None,
    }
}
