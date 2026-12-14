// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The EL evaluator: the value of an [`Expr`] over a caller's [`ValueEnv`].
//!
//! Operators evaluate to the BASE Foundation Types functions they alias
//! (LANG EL `master03-basics.adoc` §Typing: "All operators are assumed to be
//! implemented by and to map to functions defined on types"), the temporal
//! ones through `openehr_base::v1_3::foundation_types::time`. Where the EL
//! text (DEVELOPMENT) leaves the semantics open, a `NOTE` cites the FerroTASK
//! `errata` issue that decides the rule.

mod number;
mod ops;
mod ranges;

use crate::v1_1::el::ast::{Expr, ExprKind};
use crate::v1_1::el::check::literal_type;
use crate::v1_1::el::types::ElType;
use crate::v1_1::el::value::{
    ElEvalError, ElEvalErrorKind, ElIntervalValue, ElValue, ValueEnv, ValueScope,
};
use crate::v1_1::el::{ElInterval, ElLiteral, ElPrimitive};

/// The value of `expr` over `env`: `Ok(Some(value))`, `Ok(None)` when the
/// value is unknown (an absent operand, see below), or a typed error.
///
/// NOTE: FerroTASK #259: an absent operand of `not`, `and`, `or`, `xor` or
/// `implies` is unknown under Kleene's strong logic, and unknown spreads
/// through every other operator.
///
/// # Errors
/// Returns an [`ElEvalError`] for a name the environment does not hold, an
/// operator over values it is not defined on, a division by zero, an integer
/// overflow, a non-finite real, a BASE temporal function with no result, two
/// values that are not ordered, or an environment failure.
pub fn evaluate(expr: &Expr, env: &impl ValueEnv) -> Result<Option<ElValue>, ElEvalError> {
    Evaluator {
        env,
        locals: Vec::new(),
    }
    .eval(expr)
}

/// The evaluator state: the environment and the quantifier variables bound,
/// innermost last.
struct Evaluator<'e, E: ValueEnv> {
    env: &'e E,
    locals: Vec<(String, Option<ElValue>)>,
}

/// What a scoper denotes at run time.
enum Scoping {
    Value(ElValue),
    Type(String),
}

impl<E: ValueEnv> Evaluator<'_, E> {
    fn eval(&mut self, expr: &Expr) -> Result<Option<ElValue>, ElEvalError> {
        let at = expr.at;
        match &expr.kind {
            ExprKind::Literal(literal) => Ok(Some(literal_value(literal))),
            ExprKind::Structure(structure) => structure_value(structure, at).map(Some),
            ExprKind::SelfRef => Ok(self.env.self_value()),
            ExprKind::ResultRef => Ok(self.env.result_value()),
            ExprKind::BoundVariable(name) => self.env.bound_variable(name, at),
            ExprKind::TypeRef(name) => Err(error(
                at,
                ElEvalErrorKind::Unresolved {
                    name: format!("{name} (a type is no value)"),
                },
            )),
            ExprKind::Feature { scoper, name, args } => {
                self.feature(scoper.as_deref(), name, args.as_deref(), at)
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left_value = self.eval(left)?;
                if let Some(decided) = ops::short_circuit(*operator, left_value.as_ref()) {
                    return Ok(Some(ElValue::Boolean(decided)));
                }
                let right_value = self.eval(right)?;
                ops::binary(*operator, left_value.as_ref(), right_value.as_ref(), at)
            }
            ExprKind::Unary { operator, operand } => {
                let value = self.eval(operand)?;
                ops::unary(*operator, value.as_ref(), at)
            }
            ExprKind::Attached(operand) => {
                Ok(Some(ElValue::Boolean(self.eval(operand)?.is_some())))
            }
            ExprKind::Quantified {
                universal,
                variable,
                collection,
                condition,
            } => self.quantified(*universal, variable, collection, condition),
            ExprKind::Tuple(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    let Some(value) = self.eval(item)? else {
                        return Ok(None);
                    };
                    values.push(value);
                }
                Ok(Some(ElValue::Tuple(values)))
            }
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => match self.condition(condition)? {
                Some(true) => self.eval(then),
                Some(false) => self.eval(otherwise),
                None => Ok(None),
            },
            ExprKind::Matches { subject, matcher } => {
                let Some(value) = self.eval(subject)? else {
                    return Ok(None);
                };
                ranges::matches(&value, matcher, at).map(|held| Some(ElValue::Boolean(held)))
            }
            ExprKind::ConditionTable {
                branches,
                otherwise,
            } => {
                for (condition, result) in branches {
                    // NOTE: FerroTASK #261: an unknown condition before any
                    // that holds leaves the whole table unknown.
                    match self.condition(condition)? {
                        Some(true) => return self.eval(result),
                        Some(false) => {}
                        None => return Ok(None),
                    }
                }
                self.otherwise(otherwise.as_deref())
            }
            ExprKind::CaseTable {
                subject,
                branches,
                otherwise,
            } => {
                let Some(value) = self.eval(subject)? else {
                    return Ok(None);
                };
                for (range, result) in branches {
                    if ranges::in_primitive(&value, range, result.at)? {
                        return self.eval(result);
                    }
                }
                self.otherwise(otherwise.as_deref())
            }
        }
    }

    /// The `*` result of a decision table.
    ///
    /// NOTE: FerroTASK #262: a table with no `*` and no branch that holds
    /// has no value.
    fn otherwise(&mut self, otherwise: Option<&Expr>) -> Result<Option<ElValue>, ElEvalError> {
        match otherwise {
            Some(result) => self.eval(result),
            None => Ok(None),
        }
    }

    /// A condition's truth value, `None` when it is unknown.
    fn condition(&mut self, condition: &Expr) -> Result<Option<bool>, ElEvalError> {
        match self.eval(condition)? {
            None => Ok(None),
            Some(ElValue::Boolean(held)) => Ok(Some(held)),
            Some(_) => Err(error(condition.at, ElEvalErrorKind::NotBoolean)),
        }
    }

    /// `for_all` folds its conditions with Kleene `and`, `there_exists` with
    /// Kleene `or`; over an empty container they are `True` and `False`.
    fn quantified(
        &mut self,
        universal: bool,
        variable: &str,
        collection: &Expr,
        condition: &Expr,
    ) -> Result<Option<ElValue>, ElEvalError> {
        let items = match self.eval(collection)? {
            None => return Ok(None),
            Some(
                ElValue::List(items)
                | ElValue::Set(items)
                | ElValue::Array(items)
                | ElValue::Tuple(items),
            ) => items,
            Some(ElValue::Map(entries)) => entries.into_iter().map(|(_, value)| value).collect(),
            Some(_) => return Err(error(collection.at, ElEvalErrorKind::NotAContainer)),
        };
        let mut unknown = false;
        for item in items {
            self.locals.push((variable.to_owned(), Some(item)));
            let held = self.condition(condition);
            self.locals.pop();
            match held? {
                Some(held) if held != universal => return Ok(Some(ElValue::Boolean(held))),
                Some(_) => {}
                None => unknown = true,
            }
        }
        Ok((!unknown).then_some(ElValue::Boolean(universal)))
    }

    /// A variable, property, constant or call, in the scope its scoper names.
    fn feature(
        &mut self,
        scoper: Option<&Expr>,
        name: &str,
        args: Option<&[Expr]>,
        at: usize,
    ) -> Result<Option<ElValue>, ElEvalError> {
        let scoping = match scoper {
            None => None,
            Some(scoper) => match self.scoping(scoper)? {
                Some(scoping) => Some(scoping),
                // NOTE: FerroTASK #263: a feature of an absent value is absent.
                None => return Ok(None),
            },
        };
        let values = match args {
            None => None,
            Some(args) => Some(
                args.iter()
                    .map(|arg| self.eval(arg))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        if scoping.is_none()
            && values.is_none()
            && let Some((_, local)) = self.locals.iter().rev().find(|(local, _)| local == name)
        {
            return Ok(local.clone());
        }
        let scope = match &scoping {
            None => ValueScope::Context,
            Some(Scoping::Value(owner)) => ValueScope::Value(owner),
            Some(Scoping::Type(owner)) => ValueScope::Type(owner),
        };
        self.env.feature(scope, name, values.as_deref(), at)
    }

    /// What a scoper denotes, `None` when it is an absent value.
    fn scoping(&mut self, scoper: &Expr) -> Result<Option<Scoping>, ElEvalError> {
        match &scoper.kind {
            ExprKind::TypeRef(name) => Ok(Some(Scoping::Type(name.clone()))),
            ExprKind::Feature {
                scoper: None,
                name,
                args: None,
            } if name.starts_with(|c: char| c.is_ascii_uppercase()) && self.env.is_type(name) => {
                // NOTE: FerroTASK #256: a constant of the name wins over the
                // type, and an unresolved name is the type.
                match self.env.feature(ValueScope::Context, name, None, scoper.at) {
                    Ok(Some(value)) => Ok(Some(Scoping::Value(value))),
                    Ok(None) => Ok(Some(Scoping::Type(name.clone()))),
                    Err(e) if matches!(e.kind, ElEvalErrorKind::Unresolved { .. }) => {
                        Ok(Some(Scoping::Type(name.clone())))
                    }
                    Err(e) => Err(e),
                }
            }
            _ => Ok(self.eval(scoper)?.map(Scoping::Value)),
        }
    }
}

pub(crate) fn error(at: usize, kind: ElEvalErrorKind) -> ElEvalError {
    ElEvalError { at, kind }
}

/// The value a literal denotes, of the type [`literal_type`] gives it.
pub(crate) fn literal_value(literal: &ElLiteral) -> ElValue {
    match literal {
        ElLiteral::Boolean(value) => ElValue::Boolean(*value),
        ElLiteral::Integer(value) => match i32::try_from(*value) {
            Ok(value) if literal_type(literal) == ElType::Integer => ElValue::Integer(value),
            _ => ElValue::Integer64(*value),
        },
        ElLiteral::Real(value) => match number::real_of_double(*value) {
            Some(value) if literal_type(literal) == ElType::Real => ElValue::Real(value),
            _ => ElValue::Double(*value),
        },
        ElLiteral::String(text) => ElValue::String(text.clone()),
        ElLiteral::Character(value) => ElValue::Character(*value),
        ElLiteral::Date(text) => ElValue::Date(text.clone()),
        ElLiteral::Time(text) => ElValue::Time(text.clone()),
        ElLiteral::DateTime(text) => ElValue::DateTime(text.clone()),
        ElLiteral::Duration(text) => ElValue::Duration(text.clone()),
        ElLiteral::TermCode(text) => ElValue::TerminologyCode(text.clone()),
    }
}

/// The value a structured literal denotes; a set keeps the first of equal
/// values.
fn structure_value(structure: &ElPrimitive, at: usize) -> Result<ElValue, ElEvalError> {
    let values = |items: &[ElLiteral]| items.iter().map(literal_value).collect::<Vec<_>>();
    Ok(match structure {
        ElPrimitive::Value(literal) => literal_value(literal),
        ElPrimitive::List(items) => ElValue::List(values(items)),
        ElPrimitive::Array(items) => ElValue::Array(values(items)),
        ElPrimitive::Set(items) => {
            let mut unique: Vec<ElValue> = Vec::new();
            for value in values(items) {
                if !unique.contains(&value) {
                    unique.push(value);
                }
            }
            ElValue::Set(unique)
        }
        ElPrimitive::Interval(interval) => ElValue::Interval(interval_value(interval, at)?),
        ElPrimitive::Map(entries) => ElValue::Map(
            entries
                .iter()
                .map(|(key, value)| Ok((literal_value(key), structure_value(value, at)?)))
                .collect::<Result<_, ElEvalError>>()?,
        ),
    })
}

/// The value of an interval literal.
///
/// NOTE: FerroTASK #270: a `+/-` interval is the closed interval from
/// `centre - margin` to `centre + margin`, by BASE `subtract` and `add`.
pub(crate) fn interval_value(
    interval: &ElInterval,
    at: usize,
) -> Result<ElIntervalValue, ElEvalError> {
    let bound = |value: &ElLiteral, included: bool| (Box::new(literal_value(value)), included);
    Ok(match interval {
        ElInterval::Bounded { lower, upper } => ElIntervalValue {
            lower: lower.as_ref().map(|b| bound(&b.value, b.included)),
            upper: upper.as_ref().map(|b| bound(&b.value, b.included)),
        },
        ElInterval::Tolerance { centre, margin } => {
            let centre = literal_value(centre);
            let margin = literal_value(margin);
            let side = |down: bool, function: &'static str| {
                ops::shift(&centre, &margin, down)
                    .map(|value| (Box::new(value), true))
                    .ok_or_else(|| error(at, ElEvalErrorKind::Undefined { function }))
            };
            ElIntervalValue {
                lower: Some(side(true, "subtract")?),
                upper: Some(side(false, "add")?),
            }
        }
    })
}
