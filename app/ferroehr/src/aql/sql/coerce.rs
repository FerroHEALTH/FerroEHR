// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The typed coercions of a value expression and of a bound value (QUERY
//! master03 §Comparison operators, §ORDER BY, §Built-in Types), for a leaf of
//! one known type. A mixed-type (`Raw`) leaf is read by the class of the value
//! each row holds (`super::class`).

use openehr_rm::v1_2::model;
use sea_query::{BinOper, Expr, ExprTrait as _};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::Coercion;

use super::ValueMode;
use super::class::{self, Stored, TemporalKinds, moment};
use super::expr::{as_text, call, cast};
use super::instants::names_moment;

/// Apply the value coercion to a jsonb extraction base (QUERY master03
/// §Comparison operators; `DV_ORDERED` ordered-magnitude via `ext.openehr_magnitude`).
pub(super) fn coerce_value(stored: Stored, mode: ValueMode, types: &[String]) -> Expr {
    let Stored { value: base, kind } = stored;
    match mode {
        ValueMode::Raw(key) => class::key(Stored { value: base, kind }, key, types),
        ValueMode::Projection => base,
        ValueMode::Value(Coercion::Magnitude) => {
            if types.iter().any(|t| t.starts_with("DV_")) {
                call("openehr_magnitude", vec![base])
            } else {
                cast(as_text(base), "numeric")
            }
        }
        ValueMode::Value(Coercion::Boolean) => cast(as_text(base), "boolean"),
        // NOTE: RM `data_types` master07 §Partial Date/Times admits reduced
        // precision, so the leaf reads through the total `ext.openehr_timestamp`
        // — floor completion, NULL for garbage.
        ValueMode::Value(Coercion::Temporal) => {
            moment(TemporalKinds::Date, temporal_text(base, types))
        }
        ValueMode::Dated => dated(temporal_text(base, types)),
        // NOTE: QUERY master03 §LIKE takes data that "has a String representation", which the
        // serialized JSON of an object is not.
        ValueMode::Value(Coercion::Text | Coercion::Raw) => {
            if types.iter().any(|t| is_object(t)) {
                class::rendition(base, types)
            } else {
                as_text(base)
            }
        }
    }
}

/// Whether a value of the type `name` is a JSON object: a class of the RM that
/// is no foundation type.
fn is_object(name: &str) -> bool {
    model::class(name).is_some() && !model::is_foundation_type(name)
}

/// The ISO 8601 text of a date/time leaf of `types`.
fn temporal_text(base: Expr, types: &[String]) -> Expr {
    // NOTE: QUERY master03 §Dates and Times compares `context/start_time`, the DV
    // object itself, as a date/time quantity, so an object leaf reads its `value`.
    if types.iter().any(|t| t.starts_with("DV_")) {
        as_text(base.binary(BinOper::Custom("->"), cast(Expr::val("value"), "text")))
    } else {
        as_text(base)
    }
}

/// The record of the instant `text` names and `text` itself, which `MIN` and
/// `MAX` compare by the instant and then by the text; NULL for a text that
/// names no instant, which both leave out.
///
/// `OFFSET 0` keeps the planner from pulling the subqueries up, which would
/// read the instant twice an item.
fn dated(text: Expr) -> Expr {
    Expr::cust_with_exprs(
        "(SELECT CASE WHEN dated.instant IS NOT NULL THEN ROW(dated.instant, dated.written) END \
         FROM (SELECT $2 AS instant, stored.written \
               FROM (SELECT $1 AS written OFFSET 0) stored OFFSET 0) dated)",
        [
            text,
            moment(TemporalKinds::Date, Expr::cust("stored.written")),
        ],
    )
}

/// The text of the record `extreme`, the `MIN` or `MAX` of [`dated`] values.
pub(super) fn written(extreme: Expr) -> Expr {
    Expr::cust_with_exprs("to_jsonb($1) ->> 'f2'", [extreme])
}

/// Cast a bound right-hand-side value to match the comparison coercion
/// (QUERY master03 §Comparison operators).
///
/// A temporal bound routes through the same total `ext.openehr_timestamp` the
/// leaf side uses (floor completion for reduced precision), after a plan-time
/// check: a bound that is no ISO-8601 date, time or date-time, or that names a
/// day the calendar lacks, is the CALLER's defect and refuses as a typed error,
/// never a silent empty result and never a driver error surfacing as a 500.
///
/// # Errors
/// [`SqlError::UncoercibleTemporal`] when a temporal bound is not a string
/// holding an ISO-8601 date, time, or date-time (reduced precision is
/// accepted): a number, boolean or NULL bound is refused the same way.
/// [`SqlError::UncoercibleComparison`] for a Boolean or a text that is no number
/// in a numeric comparison, and for a number or a text other than `true` and
/// `false` in a Boolean one.
pub(super) fn coerce_rhs(value: sea_query::Value, coercion: Coercion) -> Result<Expr, AqlError> {
    Ok(match coercion {
        Coercion::Magnitude => numeric_value(value)?,
        Coercion::Boolean => {
            // NOTE: QUERY master03 §Built-in Types types a number literal as Integer or Real, which
            // no Boolean equals or orders against: our own design refuses the pair as the caller's.
            let refused = match &value {
                sea_query::Value::String(Some(s)) => (!s.eq_ignore_ascii_case("true")
                    && !s.eq_ignore_ascii_case("false"))
                .then_some("a text other than true and false"),
                _ => is_number(&value).then_some("a number"),
            };
            if let Some(value) = refused {
                return Err(SqlError::UncoercibleComparison {
                    value,
                    compared: "a Boolean",
                }
                .into());
            }
            cast(Expr::val(value), "boolean")
        }
        Coercion::Temporal => {
            // NOTE: QUERY master03 §Dates and Times reads a date/time as a string literal and
            // §Literals, §Comparison operators give `NULL` no comparison meaning (presence is
            // §EXISTS), so only an ISO 8601 string bounds a temporal comparison.
            if !matches!(&value, sea_query::Value::String(Some(s)) if names_moment(s)) {
                return Err(SqlError::UncoercibleTemporal.into());
            }
            moment(TemporalKinds::Date, cast(Expr::val(value), "text"))
        }
        // A mixed-type comparison that reaches a bound value here has no path
        // opposite it (a function), so the value keeps its own type.
        Coercion::Raw if is_number(&value) => numeric_cast(value),
        Coercion::Raw if matches!(value, sea_query::Value::Bool(Some(_))) => {
            cast(Expr::val(value), "boolean")
        }
        Coercion::Text | Coercion::Raw => cast(Expr::val(value), "text"),
    })
}

/// A bound value as an exact `numeric` (QUERY master03 §Real data, §Integer
/// data).
///
/// A Real binds as the shortest decimal that round-trips its double, which is
/// the literal as written whenever it names one double, and casts from that
/// text: PostgreSQL's `float8` to `numeric` cast keeps 15 significant digits
/// (PostgreSQL 18 docs §8.1.3), so a 17-digit magnitude would compare with
/// another number than the one written. Every other value casts as bound.
///
/// # Errors
/// [`SqlError::UncoercibleComparison`] for a Boolean, which no number equals
/// or orders against, and for a text that writes no number.
pub(super) fn numeric_value(value: sea_query::Value) -> Result<Expr, AqlError> {
    let refused = match &value {
        sea_query::Value::Bool(Some(_)) => Some("a Boolean"),
        sea_query::Value::String(Some(s)) => {
            (!writes_number(s)).then_some("a text that is no number")
        }
        _ => None,
    };
    if let Some(value) = refused {
        return Err(SqlError::UncoercibleComparison {
            value,
            compared: "a number",
        }
        .into());
    }
    Ok(numeric_cast(value))
}

/// Whether `text` writes a number a `numeric` holds: one a double reaches,
/// which neither overflows nor vanishes, in at most a thousand characters.
fn writes_number(text: &str) -> bool {
    let digits = text.split(['e', 'E']).next().unwrap_or_default();
    let zero = !digits.contains(|c: char| matches!(c, '1'..='9'));
    text.len() <= 1000
        && text
            .parse::<f64>()
            .is_ok_and(|number| number.is_finite() && (zero || number != 0.0))
}

/// [`numeric_value`] of a value that is no Boolean.
pub(super) fn numeric_cast(value: sea_query::Value) -> Expr {
    let exact = |r: f64| cast(Expr::val(r.to_string()), "numeric");
    match value {
        sea_query::Value::Double(Some(r)) => exact(r),
        sea_query::Value::Float(Some(r)) => exact(f64::from(r)),
        other => cast(Expr::val(other), "numeric"),
    }
}

/// Whether a bound value is a number (QUERY master03 §Integer data, §Real
/// data).
pub(super) fn is_number(value: &sea_query::Value) -> bool {
    matches!(
        value,
        sea_query::Value::TinyInt(Some(_))
            | sea_query::Value::SmallInt(Some(_))
            | sea_query::Value::Int(Some(_))
            | sea_query::Value::BigInt(Some(_))
            | sea_query::Value::TinyUnsigned(Some(_))
            | sea_query::Value::SmallUnsigned(Some(_))
            | sea_query::Value::Unsigned(Some(_))
            | sea_query::Value::BigUnsigned(Some(_))
            | sea_query::Value::Float(Some(_))
            | sea_query::Value::Double(Some(_))
    )
}
