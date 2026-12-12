// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The operators of the EL evaluator, as the BASE Foundation Types functions
//! they alias.

use std::cmp::Ordering;

use openehr_base::v1_3::foundation_types::time::iso8601_date::Iso8601Date;
use openehr_base::v1_3::foundation_types::time::iso8601_date_time::Iso8601DateTime;
use openehr_base::v1_3::foundation_types::time::iso8601_duration::Iso8601Duration;
use openehr_base::v1_3::foundation_types::time::iso8601_time::Iso8601Time;

use crate::v1_1::el::ElOperator;
use crate::v1_1::el::eval::error;
use crate::v1_1::el::eval::number::{Arithmetic, Number, finite};
use crate::v1_1::el::value::{ElEvalError, ElEvalErrorKind, ElValue};

/// The result a logical operator takes from its left operand alone, so the
/// right one is not evaluated.
///
/// NOTE: FerroTASK #260: a decided result never changes, so skipping
/// the right operand only spares its errors.
pub(super) fn short_circuit(operator: ElOperator, left: Option<&ElValue>) -> Option<bool> {
    match (operator.function, left) {
        ("conjunction", Some(ElValue::Boolean(false))) => Some(false),
        ("disjunction", Some(ElValue::Boolean(true)))
        | ("implication", Some(ElValue::Boolean(false))) => Some(true),
        _ => None,
    }
}

/// A binary operator over two possibly absent operands.
pub(super) fn binary(
    operator: ElOperator,
    left: Option<&ElValue>,
    right: Option<&ElValue>,
    at: usize,
) -> Result<Option<ElValue>, ElEvalError> {
    let refused = |left: Option<&ElValue>, right: Option<&ElValue>| {
        error(
            at,
            ElEvalErrorKind::Operands {
                operator: operator.symbol,
                operands: format!("{} and {}", kind_of(left), kind_of(right)),
            },
        )
    };
    if matches!(
        operator.function,
        "conjunction" | "disjunction" | "exclusive_disjunction" | "implication"
    ) {
        let (Ok(a), Ok(b)) = (truth(left), truth(right)) else {
            return Err(refused(left, right));
        };
        return Ok(kleene(operator.function, a, b).map(ElValue::Boolean));
    }
    let (Some(a), Some(b)) = (left, right) else {
        return Ok(None);
    };
    let result = match operator.function {
        "equal" => Some(ElValue::Boolean(values_equal(a, b))),
        "not_equal" => Some(ElValue::Boolean(!values_equal(a, b))),
        "less_than" | "less_than_or_equal" | "greater_than" | "greater_than_or_equal" => {
            let ordering = compare(a, b).ok_or_else(|| error(at, ElEvalErrorKind::Incomparable))?;
            Some(ElValue::Boolean(match operator.function {
                "less_than" => ordering == Ordering::Less,
                "less_than_or_equal" => ordering != Ordering::Greater,
                "greater_than" => ordering == Ordering::Greater,
                _ => ordering != Ordering::Less,
            }))
        }
        _ => arithmetic(operator, a, b, at)?,
    };
    result.map(Some).ok_or_else(|| refused(left, right))
}

/// A unary operator over a possibly absent operand.
pub(super) fn unary(
    operator: ElOperator,
    operand: Option<&ElValue>,
    at: usize,
) -> Result<Option<ElValue>, ElEvalError> {
    let refused = || {
        error(
            at,
            ElEvalErrorKind::Operands {
                operator: operator.symbol,
                operands: kind_of(operand).to_owned(),
            },
        )
    };
    match (operator.function, operand) {
        (_, None) => Ok(None),
        ("negation", Some(ElValue::Boolean(value))) => Ok(Some(ElValue::Boolean(!value))),
        _ => Err(refused()),
    }
}

/// The truth value of a logical operand, `Ok(None)` when absent, `Err` when
/// it is no Boolean.
fn truth(value: Option<&ElValue>) -> Result<Option<bool>, ()> {
    match value {
        None => Ok(None),
        Some(ElValue::Boolean(held)) => Ok(Some(*held)),
        Some(_) => Err(()),
    }
}

/// Kleene's strong three-valued `and`, `or`, `xor` and `implies`.
fn kleene(function: &str, a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match function {
        "conjunction" => match (a, b) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        },
        "disjunction" => match (a, b) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        "implication" => match (a, b) {
            (Some(false), _) | (_, Some(true)) => Some(true),
            (Some(true), Some(false)) => Some(false),
            _ => None,
        },
        _ => a.zip(b).map(|(a, b)| a != b),
    }
}

/// The arithmetic operators, `None` when undefined on the operands.
fn arithmetic(
    operator: ElOperator,
    a: &ElValue,
    b: &ElValue,
    at: usize,
) -> Result<Option<ElValue>, ElEvalError> {
    let symbol = operator.symbol;
    Ok(match (operator.function, a, b) {
        ("add", ElValue::String(x), ElValue::String(y)) => Some(ElValue::String(format!("{x}{y}"))),
        ("add" | "subtract", _, ElValue::Duration(d)) if is_temporal(a) => Some(
            shift(
                a,
                &ElValue::Duration(d.clone()),
                operator.function == "subtract",
            )
            .ok_or_else(|| undefined(at, operator.function))?,
        ),
        ("subtract", ElValue::Date(x), ElValue::Date(y)) => diff(Iso8601Date::diff_of(x, y), at)?,
        ("subtract", ElValue::DateTime(x), ElValue::DateTime(y)) => {
            diff(Iso8601DateTime::diff_of(x, y), at)?
        }
        ("subtract", ElValue::Time(x), ElValue::Time(y)) => diff(Iso8601Time::diff_of(x, y), at)?,
        ("multiply" | "divide", ElValue::Duration(d), number) => {
            let Some(factor) = Number::of(number) else {
                return Ok(None);
            };
            let factor = factor.double(at)?;
            let scaled = if operator.function == "multiply" {
                duration(d).multiply(factor)
            } else {
                if factor == 0.0 {
                    return Err(error(
                        at,
                        ElEvalErrorKind::DivisionByZero { operator: symbol },
                    ));
                }
                duration(d).divide(factor)
            };
            Some(ElValue::Duration(
                scaled
                    .ok_or_else(|| undefined(at, operator.function))?
                    .value,
            ))
        }
        (function, x, y) => {
            let (Some(x), Some(y)) = (Number::of(x), Number::of(y)) else {
                return Ok(None);
            };
            numeric(function, x, y, symbol, at)?.map(Number::value)
        }
    })
}

/// The numeric operators as BASE defines them on `Integer`, `Integer64`,
/// `Real` and `Double`: `add`, `subtract`, `multiply` and `modulo` at the
/// wider operand type, `divide` and `exponent` returning a `Double`.
fn numeric(
    function: &str,
    x: Number,
    y: Number,
    symbol: &'static str,
    at: usize,
) -> Result<Option<Number>, ElEvalError> {
    let arithmetic = |operation| x.arithmetic(operation, y, symbol, at).map(Some);
    match function {
        "add" => arithmetic(Arithmetic::Add),
        "subtract" => arithmetic(Arithmetic::Subtract),
        "multiply" => arithmetic(Arithmetic::Multiply),
        "modulo" => x.modulo(y, symbol, at),
        "divide" => {
            let divisor = y.double(at)?;
            if divisor == 0.0 {
                return Err(error(
                    at,
                    ElEvalErrorKind::DivisionByZero { operator: symbol },
                ));
            }
            Ok(Some(Number::Double(finite(
                x.double(at)? / divisor,
                symbol,
                at,
            )?)))
        }
        "exponent" => Ok(Some(Number::Double(finite(
            libm::pow(x.double(at)?, y.double(at)?),
            symbol,
            at,
        )?))),
        _ => Ok(None),
    }
}

fn is_temporal(value: &ElValue) -> bool {
    matches!(
        value,
        ElValue::Date(_) | ElValue::DateTime(_) | ElValue::Time(_) | ElValue::Duration(_)
    )
}

fn duration(text: &str) -> Iso8601Duration {
    Iso8601Duration {
        value: text.to_owned(),
    }
}

fn undefined(at: usize, function: &'static str) -> ElEvalError {
    error(at, ElEvalErrorKind::Undefined { function })
}

fn diff(result: Option<Iso8601Duration>, at: usize) -> Result<Option<ElValue>, ElEvalError> {
    result
        .map(|d| Some(ElValue::Duration(d.value)))
        .ok_or_else(|| undefined(at, "diff"))
}

/// `value` moved by `by` (BASE `add`, or `subtract` when `down`): a number
/// by a number, a temporal value by a duration.
pub(super) fn shift(value: &ElValue, by: &ElValue, down: bool) -> Option<ElValue> {
    let ElValue::Duration(d) = by else {
        let operation = if down {
            Arithmetic::Subtract
        } else {
            Arithmetic::Add
        };
        return Number::of(value)?
            .arithmetic(operation, Number::of(by)?, "+/-", 0)
            .ok()
            .map(Number::value);
    };
    let by = duration(d);
    match value {
        ElValue::Date(text) => {
            let date = Iso8601Date {
                value: text.clone(),
            };
            if down {
                date.subtract(&by)
            } else {
                date.add(&by)
            }
            .map(|r| ElValue::Date(r.value))
        }
        ElValue::DateTime(text) => {
            let at = Iso8601DateTime {
                value: text.clone(),
            };
            if down { at.subtract(&by) } else { at.add(&by) }.map(|r| ElValue::DateTime(r.value))
        }
        ElValue::Time(text) => {
            let time = Iso8601Time {
                value: text.clone(),
            };
            if down {
                time.subtract(&by)
            } else {
                time.add(&by)
            }
            .map(|r| ElValue::Time(r.value))
        }
        ElValue::Duration(text) => {
            let own = duration(text);
            if down {
                own.subtract(&by)
            } else {
                own.add(&by)
            }
            .map(|r| ElValue::Duration(r.value))
        }
        _ => None,
    }
}

/// Two values in the order the Foundation Types give them, `None` when they
/// are not ordered against each other.
///
/// NOTE: FerroTASK #267: BASE `String.less_than` is Unicode scalar
/// order, with no locale.
pub(super) fn compare(a: &ElValue, b: &ElValue) -> Option<Ordering> {
    match (a, b) {
        (ElValue::String(x), ElValue::String(y)) => Some(x.cmp(y)),
        (ElValue::Character(x), ElValue::Character(y)) => Some(x.cmp(y)),
        (ElValue::Date(x), ElValue::Date(y)) => {
            Iso8601Date { value: x.clone() }.partial_cmp(&Iso8601Date { value: y.clone() })
        }
        (ElValue::DateTime(x), ElValue::DateTime(y)) => {
            Iso8601DateTime { value: x.clone() }.partial_cmp(&Iso8601DateTime { value: y.clone() })
        }
        (ElValue::Time(x), ElValue::Time(y)) => {
            Iso8601Time { value: x.clone() }.partial_cmp(&Iso8601Time { value: y.clone() })
        }
        (ElValue::Duration(x), ElValue::Duration(y)) => duration(x).partial_cmp(&duration(y)),
        _ => Number::of(a)?.compare(Number::of(b)?),
    }
}

/// `Any._equal_()`.
///
/// NOTE: FerroTASK #271: value equality for the primitive types, sets
/// and maps whatever their order, numbers by value, model instances by identity.
pub(super) fn values_equal(a: &ElValue, b: &ElValue) -> bool {
    match (a, b) {
        (ElValue::Set(x), ElValue::Set(y)) => {
            x.len() == y.len() && x.iter().all(|i| y.iter().any(|j| values_equal(i, j)))
        }
        (ElValue::Map(x), ElValue::Map(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| {
                    y.iter()
                        .any(|(l, w)| values_equal(k, l) && values_equal(v, w))
                })
        }
        (ElValue::List(x), ElValue::List(y))
        | (ElValue::Array(x), ElValue::Array(y))
        | (ElValue::Tuple(x), ElValue::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(i, j)| values_equal(i, j))
        }
        (ElValue::Date(_), ElValue::Date(_))
        | (ElValue::DateTime(_), ElValue::DateTime(_))
        | (ElValue::Time(_), ElValue::Time(_))
        | (ElValue::Duration(_), ElValue::Duration(_)) => {
            a == b || compare(a, b) == Some(Ordering::Equal)
        }
        _ if Number::of(a).is_some() && Number::of(b).is_some() => {
            compare(a, b) == Some(Ordering::Equal)
        }
        _ => a == b,
    }
}

/// The kind of a value, for an error message; never its content.
fn kind_of(value: Option<&ElValue>) -> &'static str {
    match value {
        None => "an absent value",
        Some(ElValue::Boolean(_)) => "Boolean",
        Some(ElValue::Integer(_)) => "Integer",
        Some(ElValue::Integer64(_)) => "Integer64",
        Some(ElValue::Real(_)) => "Real",
        Some(ElValue::Double(_)) => "Double",
        Some(ElValue::String(_)) => "String",
        Some(ElValue::Character(_)) => "Character",
        Some(ElValue::Date(_)) => "Date",
        Some(ElValue::Time(_)) => "Time",
        Some(ElValue::DateTime(_)) => "Date_time",
        Some(ElValue::Duration(_)) => "Duration",
        Some(ElValue::TerminologyCode(_)) => "Terminology_code",
        Some(ElValue::List(_)) => "List",
        Some(ElValue::Set(_)) => "Set",
        Some(ElValue::Array(_)) => "Array",
        Some(ElValue::Map(_)) => "Map",
        Some(ElValue::Interval(_)) => "Interval",
        Some(ElValue::Tuple(_)) => "tuple",
        Some(ElValue::Object(_)) => "a model instance",
    }
}

/// The BASE `diff` of two temporal texts.
trait DiffOf {
    fn diff_of(a: &str, b: &str) -> Option<Iso8601Duration>;
}

impl DiffOf for Iso8601Date {
    fn diff_of(a: &str, b: &str) -> Option<Iso8601Duration> {
        Iso8601Date {
            value: a.to_owned(),
        }
        .diff(&Iso8601Date {
            value: b.to_owned(),
        })
    }
}

impl DiffOf for Iso8601DateTime {
    fn diff_of(a: &str, b: &str) -> Option<Iso8601Duration> {
        Iso8601DateTime {
            value: a.to_owned(),
        }
        .diff(&Iso8601DateTime {
            value: b.to_owned(),
        })
    }
}

impl DiffOf for Iso8601Time {
    fn diff_of(a: &str, b: &str) -> Option<Iso8601Duration> {
        Iso8601Time {
            value: a.to_owned(),
        }
        .diff(&Iso8601Time {
            value: b.to_owned(),
        })
    }
}
