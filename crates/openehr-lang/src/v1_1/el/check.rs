// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The EL type checker: the type of an [`Expr`] over a caller's [`TypeEnv`].
//!
//! The operator rules are the EL operator tables (LANG EL
//! `master05-expressions.adoc` §Primitive Operators) with the signatures the
//! BASE Foundation Types give the functions they alias
//! (`BASE/docs/UML/classes/org.openehr.base.foundation_types.*`): `Integer`
//! and `Real` `divide` and `exponent` return `Double`, `modulo` is integral,
//! `Iso8601_duration` multiplies and divides by a number, and the temporal
//! types add and subtract durations and `diff` to a duration. Where the text
//! leaves typing open, a `NOTE` cites the FerroTASK `errata` issue that
//! decides the rule.

use crate::v1_1::el::ast::{Expr, ExprKind};
use crate::v1_1::el::types::{ElType, ElTypeError, ElTypeErrorKind, Operands, Scope, TypeEnv};
use crate::v1_1::el::{ElInterval, ElLiteral, ElMatcher, ElOperator, ElPrimitive};

/// The type of `expr` over `env`.
///
/// # Errors
/// Returns the first [`ElTypeError`] in source order of evaluation: a name
/// that does not resolve, an operator over operands it is not defined on, a
/// condition that is not `Boolean`, results with no common type, or a value
/// range over another type than its subject.
pub fn check(expr: &Expr, env: &impl TypeEnv) -> Result<ElType, ElTypeError> {
    Checker {
        env,
        locals: Vec::new(),
    }
    .check(expr)
}

/// Whether `sub` conforms to `sup` under `env`.
///
/// NOTE: FerroTASK #252: numbers promote `Integer` < `Integer64` < `Real`
/// < `Double`.
///
/// `Any` takes every type; a numeric type conforms to every numeric type of
/// a higher rank (LANG EL `master03-basics.adoc` §Primitive Types: "Automatic
/// type promotion from `Integer` to `Real`"); containers and intervals
/// conform item-wise (§Interval Type extends the promotion to
/// `Interval<Integer>`), and an item type `Any` is an empty literal, which
/// conforms to any container of its kind. A type the environment converts
/// ([`TypeEnv::conversion`]) also conforms wherever its conversion does.
#[must_use]
pub fn conforms(sub: &ElType, sup: &ElType, env: &impl TypeEnv) -> bool {
    conforms_as_is(sub, sup, env)
        || env
            .conversion(sub)
            .is_some_and(|converted| conforms_as_is(&converted, sup, env))
}

/// Whether `sub` conforms to `sup` with no conversion of `sub` itself.
fn conforms_as_is(sub: &ElType, sup: &ElType, env: &impl TypeEnv) -> bool {
    if sub == sup || *sup == ElType::Any {
        return true;
    }
    match (sub, sup) {
        (ElType::List(a), ElType::List(b))
        | (ElType::Set(a), ElType::Set(b))
        | (ElType::Array(a), ElType::Array(b))
        | (ElType::Interval(a), ElType::Interval(b)) => **a == ElType::Any || conforms(a, b, env),
        (ElType::Map(ka, va), ElType::Map(kb, vb)) => {
            conforms(ka, kb, env) && conforms(va, vb, env)
        }
        (ElType::Tuple(a), ElType::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| conforms(x, y, env))
        }
        (ElType::Model(a), ElType::Model(b)) => env.model_conforms(a, b),
        _ => matches!(
            (sub.numeric_rank(), sup.numeric_rank()),
            (Some(a), Some(b)) if a <= b
        ),
    }
}

/// The checker state: the environment and the quantifier variables in scope,
/// innermost last.
struct Checker<'e, E: TypeEnv> {
    env: &'e E,
    locals: Vec<(String, ElType)>,
}

/// What a scoper denotes.
enum Scoping {
    Value(ElType),
    Type(String),
}

impl<E: TypeEnv> Checker<'_, E> {
    fn check(&mut self, expr: &Expr) -> Result<ElType, ElTypeError> {
        let at = expr.at;
        match &expr.kind {
            ExprKind::Literal(literal) => Ok(literal_type(literal)),
            ExprKind::Structure(structure) => structure_type(structure, at),
            ExprKind::SelfRef => self.env.self_type().ok_or(ElTypeError {
                at,
                kind: ElTypeErrorKind::NoSuchVariable { name: "Self" },
            }),
            ExprKind::ResultRef => self.env.result_type().ok_or(ElTypeError {
                at,
                kind: ElTypeErrorKind::NoSuchVariable { name: "Result" },
            }),
            ExprKind::BoundVariable(name) => self
                .env
                .bound_variable(name)
                .ok_or_else(|| unresolved(&format!("${name}"), at)),
            ExprKind::TypeRef(name) => Err(ElTypeError {
                at,
                kind: ElTypeErrorKind::Unresolved {
                    name: format!("{name} (a type is no value)"),
                },
            }),
            ExprKind::Feature { scoper, name, args } => {
                self.feature(scoper.as_deref(), name, args.as_deref(), at)
            }
            ExprKind::Binary {
                operator,
                left,
                right,
            } => {
                let left = self.check(left)?;
                let right = self.check(right)?;
                self.binary(*operator, &left, &right, at)
            }
            ExprKind::Unary { operator, operand } => {
                let operand = self.check(operand)?;
                self.unary(*operator, &operand, at)
            }
            ExprKind::Attached(operand) => {
                self.check(operand)?;
                Ok(ElType::Boolean)
            }
            ExprKind::Quantified {
                variable,
                collection,
                condition,
                ..
            } => self.quantified(variable, collection, condition),
            ExprKind::Tuple(items) => Ok(ElType::Tuple(
                items
                    .iter()
                    .map(|item| self.check(item))
                    .collect::<Result<_, _>>()?,
            )),
            ExprKind::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let tested = self.check(condition)?;
                require_boolean(&tested, condition.at)?;
                let then = self.check(then)?;
                let otherwise = self.check(otherwise)?;
                self.common(then, otherwise, at)
            }
            ExprKind::Matches { subject, matcher } => {
                let tested = self.check(subject)?;
                if !matcher_ranges_over(matcher, &tested) {
                    return Err(ElTypeError {
                        at,
                        kind: ElTypeErrorKind::RangeMismatch { subject: tested },
                    });
                }
                Ok(ElType::Boolean)
            }
            ExprKind::ConditionTable {
                branches,
                otherwise,
            } => self.condition_table(branches, otherwise.as_deref()),
            ExprKind::CaseTable {
                subject,
                branches,
                otherwise,
            } => self.case_table(subject, branches, otherwise.as_deref()),
        }
    }

    /// `for_all` and `there_exists`: the condition is typed with the
    /// variable bound to the container's item type.
    fn quantified(
        &mut self,
        variable: &str,
        collection: &Expr,
        condition: &Expr,
    ) -> Result<ElType, ElTypeError> {
        let container = self.check(collection)?;
        let Some(item) = container.item_type().cloned() else {
            return Err(ElTypeError {
                at: collection.at,
                kind: ElTypeErrorKind::NotAContainer { found: container },
            });
        };
        self.locals.push((variable.to_owned(), item));
        let body = self.check(condition);
        self.locals.pop();
        require_boolean(&body?, condition.at)?;
        Ok(ElType::Boolean)
    }

    /// A condition chain: Boolean conditions, results of one common type.
    fn condition_table(
        &mut self,
        branches: &[(Expr, Expr)],
        otherwise: Option<&Expr>,
    ) -> Result<ElType, ElTypeError> {
        let mut result: Option<ElType> = None;
        for (condition, value) in branches {
            let tested = self.check(condition)?;
            require_boolean(&tested, condition.at)?;
            result = Some(self.fold(result, value)?);
        }
        self.finish_table(result, otherwise)
    }

    /// A case table: ranges over the subject's type, results of one common
    /// type.
    fn case_table(
        &mut self,
        subject: &Expr,
        branches: &[(ElPrimitive, Expr)],
        otherwise: Option<&Expr>,
    ) -> Result<ElType, ElTypeError> {
        let tested = self.check(subject)?;
        let mut result: Option<ElType> = None;
        for (range, value) in branches {
            if !primitive_ranges_over(range, &tested) {
                return Err(ElTypeError {
                    at: value.at,
                    kind: ElTypeErrorKind::RangeMismatch {
                        subject: tested.clone(),
                    },
                });
            }
            result = Some(self.fold(result, value)?);
        }
        self.finish_table(result, otherwise)
    }

    /// Folds one more branch result into the common result type so far.
    fn fold(&mut self, so_far: Option<ElType>, value: &Expr) -> Result<ElType, ElTypeError> {
        let next = self.check(value)?;
        match so_far {
            None => Ok(next),
            Some(previous) => self.common(previous, next, value.at),
        }
    }

    /// The result type of a decision table, its `*` branch included.
    fn finish_table(
        &mut self,
        result: Option<ElType>,
        otherwise: Option<&Expr>,
    ) -> Result<ElType, ElTypeError> {
        match otherwise {
            Some(value) => self.fold(result, value),
            None => Ok(result.unwrap_or(ElType::Any)),
        }
    }

    /// The common type of two results: the one the other conforms to.
    ///
    /// NOTE: FerroTASK #255: the wider of two conforming result types.
    fn common(&self, first: ElType, second: ElType, at: usize) -> Result<ElType, ElTypeError> {
        if conforms(&first, &second, self.env) {
            Ok(second)
        } else if conforms(&second, &first, self.env) {
            Ok(first)
        } else {
            Err(ElTypeError {
                at,
                kind: ElTypeErrorKind::NoCommonType { first, second },
            })
        }
    }

    /// A variable, property, constant or call, in the scope its scoper names.
    fn feature(
        &mut self,
        scoper: Option<&Expr>,
        name: &str,
        args: Option<&[Expr]>,
        at: usize,
    ) -> Result<ElType, ElTypeError> {
        let scoping = match scoper {
            None => None,
            Some(scoper) => Some(self.scoping(scoper)?),
        };
        let arg_types = match args {
            None => None,
            Some(args) => Some(
                args.iter()
                    .map(|arg| self.check(arg))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        if scoping.is_none()
            && arg_types.is_none()
            && let Some((_, local)) = self.locals.iter().rev().find(|(local, _)| local == name)
        {
            return Ok(local.clone());
        }
        let scope = match &scoping {
            None => Scope::Context,
            Some(Scoping::Value(owner)) => Scope::Value(owner),
            Some(Scoping::Type(owner)) => Scope::Type(owner),
        };
        self.env
            .feature(scope, name, arg_types.as_deref())
            .ok_or_else(|| unresolved(name, at))
    }

    /// What a scoper denotes: a type reference, or the value of an expression.
    ///
    /// NOTE: FerroTASK #256: a plain upper-case scoper is the constant
    /// first, then the type.
    fn scoping(&mut self, scoper: &Expr) -> Result<Scoping, ElTypeError> {
        match &scoper.kind {
            ExprKind::TypeRef(name) => Ok(Scoping::Type(name.clone())),
            ExprKind::Feature {
                scoper: None,
                name,
                args: None,
            } if name.starts_with(|c: char| c.is_ascii_uppercase())
                && self.env.feature(Scope::Context, name, None).is_none()
                && self.env.is_type(name) =>
            {
                Ok(Scoping::Type(name.clone()))
            }
            _ => Ok(Scoping::Value(self.check(scoper)?)),
        }
    }

    /// The result type of a binary operator over `left` and `right`: the
    /// environment's answer, else the table's over the operands as they are,
    /// else the table's over their conversions.
    fn binary(
        &self,
        operator: ElOperator,
        left: &ElType,
        right: &ElType,
        at: usize,
    ) -> Result<ElType, ElTypeError> {
        self.env
            .operator(operator, Operands::Binary(left, right))
            .or_else(|| self.binary_table(operator, left, right))
            .or_else(|| {
                let converted_left = self.env.conversion(left);
                let converted_right = self.env.conversion(right);
                if converted_left.is_none() && converted_right.is_none() {
                    return None;
                }
                self.binary_table(
                    operator,
                    converted_left.as_ref().unwrap_or(left),
                    converted_right.as_ref().unwrap_or(right),
                )
            })
            .ok_or_else(|| ElTypeError {
                at,
                kind: ElTypeErrorKind::Operands {
                    operator: operator.symbol,
                    operands: format!("{left} and {right}"),
                },
            })
    }

    /// The result type the EL operator tables give a binary operator over
    /// `left` and `right`.
    fn binary_table(&self, operator: ElOperator, left: &ElType, right: &ElType) -> Option<ElType> {
        let numeric = left.numeric_rank().zip(right.numeric_rank());
        match operator.function {
            "conjunction" | "disjunction" | "exclusive_disjunction" | "implication" => {
                (*left == ElType::Boolean && *right == ElType::Boolean).then_some(ElType::Boolean)
            }
            // NOTE: FerroTASK #254: two values compare when either type
            // conforms to the other.
            "equal" | "not_equal" => (conforms(left, right, self.env)
                || conforms(right, left, self.env))
            .then_some(ElType::Boolean),
            "less_than" | "less_than_or_equal" | "greater_than" | "greater_than_or_equal" => {
                (numeric.is_some() || (left == right && left.is_ordered()))
                    .then_some(ElType::Boolean)
            }
            "add" => match (left, right) {
                _ if numeric.is_some() => wider(left, right),
                (ElType::String, ElType::String) => Some(ElType::String),
                (
                    ElType::Date | ElType::DateTime | ElType::Time | ElType::Duration,
                    ElType::Duration,
                ) => Some(left.clone()),
                _ => None,
            },
            "subtract" => match (left, right) {
                _ if numeric.is_some() => wider(left, right),
                (
                    ElType::Date | ElType::DateTime | ElType::Time | ElType::Duration,
                    ElType::Duration,
                ) => Some(left.clone()),
                // `diff`: two dates, date-times or times differ by a duration.
                (ElType::Date | ElType::DateTime | ElType::Time, _) if left == right => {
                    Some(ElType::Duration)
                }
                _ => None,
            },
            "multiply" => match (left, right) {
                _ if numeric.is_some() => wider(left, right),
                (ElType::Duration, other) if other.numeric_rank().is_some() => {
                    Some(ElType::Duration)
                }
                _ => None,
            },
            "divide" => match (left, right) {
                _ if numeric.is_some() => Some(ElType::Double),
                (ElType::Duration, other) if other.numeric_rank().is_some() => {
                    Some(ElType::Duration)
                }
                _ => None,
            },
            "modulo" => (left.is_integral() && right.is_integral())
                .then(|| wider(left, right))
                .flatten(),
            "exponent" => numeric.map(|_| ElType::Double),
            _ => None,
        }
    }

    /// The result type of a unary operator: the environment's answer, else
    /// the table's over the operand, else the table's over its conversion.
    fn unary(
        &self,
        operator: ElOperator,
        operand: &ElType,
        at: usize,
    ) -> Result<ElType, ElTypeError> {
        self.env
            .operator(operator, Operands::Unary(operand))
            .or_else(|| unary_table(operator, operand))
            .or_else(|| {
                self.env
                    .conversion(operand)
                    .and_then(|converted| unary_table(operator, &converted))
            })
            .ok_or_else(|| ElTypeError {
                at,
                kind: ElTypeErrorKind::Operands {
                    operator: operator.symbol,
                    operands: operand.to_string(),
                },
            })
    }
}

/// The result type the EL operator tables give a unary operator.
fn unary_table(operator: ElOperator, operand: &ElType) -> Option<ElType> {
    match operator.function {
        "negation" => (*operand == ElType::Boolean).then_some(ElType::Boolean),
        _ => None,
    }
}

/// The wider of two numeric types.
fn wider(left: &ElType, right: &ElType) -> Option<ElType> {
    let (a, b) = left.numeric_rank().zip(right.numeric_rank())?;
    Some(if a >= b { left.clone() } else { right.clone() })
}

/// Refuses a non-`Boolean` condition.
fn require_boolean(found: &ElType, at: usize) -> Result<(), ElTypeError> {
    if *found == ElType::Boolean {
        Ok(())
    } else {
        Err(ElTypeError {
            at,
            kind: ElTypeErrorKind::NotBoolean {
                found: found.clone(),
            },
        })
    }
}

fn unresolved(name: &str, at: usize) -> ElTypeError {
    ElTypeError {
        at,
        kind: ElTypeErrorKind::Unresolved {
            name: name.to_owned(),
        },
    }
}

/// The type of a literal.
///
/// LANG EL `master04-terminal_entities.adoc` §Literals gives `Integer` the
/// range −2^31 to 2^31−1 and `Real` the binary32 range up to 3.4028235 ×
/// 10^38, the sizes of BASE `foundation_types`; a wider integer literal is an
/// `Integer64` and a wider real literal a `Double`.
///
/// NOTE: FerroTASK #251: a literal past the `Integer` or `Real` range
/// is an `Integer64` or a `Double`.
#[must_use]
pub fn literal_type(literal: &ElLiteral) -> ElType {
    match literal {
        ElLiteral::Boolean(_) => ElType::Boolean,
        ElLiteral::Integer(value) => {
            if i32::try_from(*value).is_ok() {
                ElType::Integer
            } else {
                ElType::Integer64
            }
        }
        ElLiteral::Real(value) => {
            if value.abs() <= f64::from(f32::MAX) {
                ElType::Real
            } else {
                ElType::Double
            }
        }
        ElLiteral::String(_) => ElType::String,
        ElLiteral::Character(_) => ElType::Character,
        ElLiteral::Date(_) => ElType::Date,
        ElLiteral::Time(_) => ElType::Time,
        ElLiteral::DateTime(_) => ElType::DateTime,
        ElLiteral::Duration(_) => ElType::Duration,
        ElLiteral::TermCode(_) => ElType::TerminologyCode,
    }
}

/// The item type of a homogeneous literal list: the widest of its types, or
/// `Any` when it is empty.
fn items_type(values: &[ElLiteral]) -> ElType {
    values
        .iter()
        .map(literal_type)
        .reduce(|a, b| wider(&a, &b).unwrap_or(a))
        .unwrap_or(ElType::Any)
}

/// The type of a structured literal.
fn structure_type(structure: &ElPrimitive, at: usize) -> Result<ElType, ElTypeError> {
    Ok(match structure {
        ElPrimitive::Value(literal) => literal_type(literal),
        ElPrimitive::List(values) => ElType::List(Box::new(items_type(values))),
        ElPrimitive::Array(values) => ElType::Array(Box::new(items_type(values))),
        ElPrimitive::Set(values) => ElType::Set(Box::new(items_type(values))),
        ElPrimitive::Interval(interval) => ElType::Interval(Box::new(interval_type(interval))),
        ElPrimitive::Map(entries) => {
            let key = items_type(&entries.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
            let mut value: Option<ElType> = None;
            for (_, item) in entries {
                let next = structure_type(item, at)?;
                value = Some(match value {
                    None => next,
                    Some(previous) if previous == next => previous,
                    Some(previous) => wider(&previous, &next).ok_or(ElTypeError {
                        at,
                        kind: ElTypeErrorKind::NoCommonType {
                            first: previous,
                            second: next,
                        },
                    })?,
                });
            }
            ElType::Map(Box::new(key), Box::new(value.unwrap_or(ElType::Any)))
        }
    })
}

/// The type an interval bounds.
fn interval_type(interval: &ElInterval) -> ElType {
    match interval {
        ElInterval::Bounded { lower, upper } => lower
            .iter()
            .chain(upper)
            .map(|bound| literal_type(&bound.value))
            .reduce(|a, b| wider(&a, &b).unwrap_or(a))
            .unwrap_or(ElType::Any),
        ElInterval::Tolerance { centre, .. } => literal_type(centre),
    }
}

/// Whether a value of type `item` can lie in a range over `subject`.
///
/// NOTE: FerroTASK #258: the same type, or two numerics.
fn comparable(item: &ElType, subject: &ElType) -> bool {
    item == subject || (item.numeric_rank().is_some() && subject.numeric_rank().is_some())
}

/// Whether a `matches` value range ranges over `subject`.
fn matcher_ranges_over(matcher: &ElMatcher, subject: &ElType) -> bool {
    match matcher {
        ElMatcher::Values(values) => values
            .iter()
            .all(|value| comparable(&literal_type(value), subject)),
        ElMatcher::Intervals(intervals) => intervals
            .iter()
            .all(|interval| comparable(&interval_type(interval), subject)),
        ElMatcher::Regex(_) => *subject == ElType::String,
        ElMatcher::Pattern { pattern, .. } => *subject == pattern_type(pattern),
    }
}

/// The type a constraint pattern constrains (`DATE_CONSTRAINT_PATTERN` and
/// its siblings in `Cadl2PrimitiveConstraintsLexer.g4`).
fn pattern_type(pattern: &str) -> ElType {
    if pattern.starts_with(['P', 'p']) {
        ElType::Duration
    } else if pattern.contains('T') {
        ElType::DateTime
    } else if pattern.contains(':') {
        ElType::Time
    } else {
        ElType::Date
    }
}

/// Whether a case-table branch range ranges over `subject`: a value, an
/// interval, or a list, array or set of values a subject may equal.
fn primitive_ranges_over(range: &ElPrimitive, subject: &ElType) -> bool {
    match range {
        ElPrimitive::Value(value) => comparable(&literal_type(value), subject),
        ElPrimitive::Interval(interval) => comparable(&interval_type(interval), subject),
        ElPrimitive::List(values) | ElPrimitive::Array(values) | ElPrimitive::Set(values) => values
            .iter()
            .all(|value| comparable(&literal_type(value), subject)),
        ElPrimitive::Map(_) => false,
    }
}
