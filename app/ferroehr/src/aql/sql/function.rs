// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The whitelisted scalar functions (QUERY master03 §Functions) and the kind
//! of value each takes and gives.
//!
//! A function joins a comparison as a literal of the value it gives would,
//! and a pair that does not compare is refused before the statement runs, so
//! no value a query names reaches PostgreSQL as a type error. No openEHR spec
//! governs the SQL shapes: our own design.

use sea_query::Expr;

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{Coercion, Operand};
use openehr_query::ast::{BuiltinFunction, DateTimeFunction, NumericFunction, StringFunction};

use super::class::{Key, TemporalKinds};
use super::expr::{call, cast};
use super::{Builder, ValueMode};

/// `value`, which `what` gives as a `held`, read as a `wanted`.
///
/// Every value has a text, a date/time the one the result set writes for it,
/// and a text is read as a date/time as a literal of that text is (QUERY
/// master03 §Dates and Times), partial ones included.
///
/// # Errors
/// [`SqlError::MismatchedKind`] for any other two kinds.
pub(super) fn read_as(
    value: Expr,
    held: Coercion,
    wanted: Coercion,
    what: &str,
) -> Result<Expr, AqlError> {
    Ok(match (held, wanted) {
        (Coercion::Text, Coercion::Text | Coercion::Raw)
        | (Coercion::Magnitude, Coercion::Magnitude)
        | (Coercion::Boolean, Coercion::Boolean)
        | (Coercion::Temporal, Coercion::Temporal) => value,
        (Coercion::Temporal, Coercion::Text | Coercion::Raw) => {
            Expr::cust_with_exprs("to_jsonb($1) #>> '{}'::text[]", [value])
        }
        (_, Coercion::Text | Coercion::Raw) => cast(value, "text"),
        (Coercion::Text, Coercion::Temporal) => call("openehr_timestamp", vec![value]),
        _ => {
            return Err(SqlError::MismatchedKind {
                what: what.to_owned(),
                held: kind(held),
                wanted: kind(wanted),
            }
            .into());
        }
    })
}

/// The name of a kind of value in a refusal.
const fn kind(coercion: Coercion) -> &'static str {
    match coercion {
        Coercion::Magnitude => "a number",
        Coercion::Text => "a text",
        Coercion::Temporal => "a date/time",
        Coercion::Boolean => "a Boolean",
        Coercion::Raw => "a value of any type",
    }
}

/// The date/time a String of `func` is (QUERY master03 §Date and time
/// functions), `None` for any other function.
pub(super) const fn moment_given(func: BuiltinFunction) -> Option<TemporalKinds> {
    match func {
        BuiltinFunction::DateTime(DateTimeFunction::CurrentTime) => Some(TemporalKinds::Time),
        BuiltinFunction::DateTime(
            DateTimeFunction::CurrentDate
            | DateTimeFunction::CurrentDateTime
            | DateTimeFunction::Now,
        ) => Some(TemporalKinds::Date),
        BuiltinFunction::DateTime(DateTimeFunction::CurrentTimezone)
        | BuiltinFunction::String(_)
        | BuiltinFunction::Numeric(_) => None,
    }
}

/// The number `value` as an `int4`, one past its range as the nearest bound,
/// which means the same to `substr` and `round`.
fn bounded_int4(value: Expr) -> Expr {
    Expr::cust_with_exprs(
        "CASE WHEN $1 > 2147483647 THEN 2147483647 \
         WHEN $1 < -2147483647 THEN -2147483647 ELSE ($1)::int4 END",
        [value],
    )
}

impl Builder<'_> {
    /// Argument `at` of `func`, read as the kind `wanted` its signature names.
    ///
    /// # Errors
    /// [`SqlError::MismatchedKind`] for a path or a function of another kind,
    /// and the operand lowerings.
    fn argument(
        &mut self,
        func: BuiltinFunction,
        args: &[Operand],
        at: usize,
        wanted: Coercion,
    ) -> Result<Expr, AqlError> {
        // Arity was validated at lowering, but the argument is still fetched
        // rather than indexed: a lowering defect must surface as a typed reject,
        // never a panic on a request path.
        let arg = args.get(at).ok_or_else(|| {
            SqlError::Unsupported(format!(
                "{} called with {} argument(s); argument {at} is missing",
                func.as_str(),
                args.len()
            ))
        })?;
        let Operand::Path(path) = arg else {
            return self.operand_value(arg, wanted);
        };
        let mode = match (path.coercion(), wanted) {
            (_, Coercion::Text) => ValueMode::Value(Coercion::Text),
            (Coercion::Raw, Coercion::Magnitude) => ValueMode::Raw(Key::Number),
            (held, wanted) if held == wanted => ValueMode::Value(wanted),
            (held, wanted) => {
                return Err(SqlError::MismatchedKind {
                    what: format!("a path in {}", func.as_str()),
                    held: kind(held),
                    wanted: kind(wanted),
                }
                .into());
            }
        };
        self.value_expr(path, mode)
    }

    /// Render a whitelisted scalar function call (QUERY master03 §Functions) to
    /// `PostgreSQL`. Arity was validated at lowering; argument typing follows each
    /// function's declared signature (string args extract as text, numeric args
    /// through the magnitude coercion).
    ///
    /// An argument no result is defined for, a divisor of 0 or a length below
    /// 0, gives `NULL`, no value, so one stored row never fails the statement
    /// of every other: the text is silent, our own design.
    ///
    /// # Errors
    /// [`SqlError::MismatchedKind`] for an argument of another kind than the
    /// function takes, and the operand lowerings.
    pub(super) fn scalar_fn_expr(
        &mut self,
        func: BuiltinFunction,
        args: &[Operand],
    ) -> Result<Expr, AqlError> {
        let text = |this: &mut Self, i: usize| this.argument(func, args, i, Coercion::Text);
        let num = |this: &mut Self, i: usize| this.argument(func, args, i, Coercion::Magnitude);
        Ok(match func {
            BuiltinFunction::String(StringFunction::Length) => {
                Expr::cust_with_exprs("length($1)", [text(self, 0)?])
            }
            // SUBSTRING(expression, position[, length]) — 1-based positions,
            // omitted length extracts to end-of-string (PG substr matches).
            BuiltinFunction::String(StringFunction::Substring) => match args.len() {
                2 => Expr::cust_with_exprs(
                    "substr($1, $2)",
                    [text(self, 0)?, bounded_int4(num(self, 1)?)],
                ),
                _ => Expr::cust_with_exprs(
                    "CASE WHEN $3 >= 0 THEN substr($1, $2, $3) END",
                    [
                        text(self, 0)?,
                        bounded_int4(num(self, 1)?),
                        bounded_int4(num(self, 2)?),
                    ],
                ),
            },
            // POSITION(substring, expression): 1-based index of the first
            // occurrence, 0 when absent — exactly PG strpos(expression, sub).
            BuiltinFunction::String(StringFunction::Position) => {
                Expr::cust_with_exprs("strpos($2, $1)", [text(self, 0)?, text(self, 1)?])
            }
            // The string function CONTAINS(expression, substring) → Boolean.
            BuiltinFunction::String(StringFunction::Contains) => {
                Expr::cust_with_exprs("(strpos($1, $2) > 0)", [text(self, 0)?, text(self, 1)?])
            }
            BuiltinFunction::String(
                string @ (StringFunction::Concat | StringFunction::ConcatWs),
            ) => {
                let name = if string == StringFunction::Concat {
                    "concat"
                } else {
                    "concat_ws"
                };
                let rendered = (0..args.len())
                    .map(|i| text(self, i))
                    .collect::<Result<Vec<_>, _>>()?;
                let placeholders = (1..=rendered.len())
                    .map(|n| format!("${n}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                Expr::cust_with_exprs(format!("{name}({placeholders})"), rendered)
            }
            BuiltinFunction::Numeric(NumericFunction::Abs) => {
                Expr::cust_with_exprs("abs($1)", [num(self, 0)?])
            }
            BuiltinFunction::Numeric(NumericFunction::Mod) => Expr::cust_with_exprs(
                "mod(($1)::numeric, nullif(($2)::numeric, 0))",
                [num(self, 0)?, num(self, 1)?],
            ),
            // CEIL/FLOOR return an Integer (QUERY master03 §Numeric functions):
            // the numeric of scale 0, which no stored Real overflows.
            BuiltinFunction::Numeric(NumericFunction::Ceil) => {
                Expr::cust_with_exprs("ceil(($1)::numeric)", [num(self, 0)?])
            }
            BuiltinFunction::Numeric(NumericFunction::Floor) => {
                Expr::cust_with_exprs("floor(($1)::numeric)", [num(self, 0)?])
            }
            // ROUND(expression[, decimal]) — decimal defaults to 0.
            // NOTE: QUERY master03 §ROUND fixes no mode; the `::numeric` cast
            // pins half-away-from-zero (PostgreSQL docs §Mathematical
            // Functions — numeric ties round away from zero), test-pinned.
            BuiltinFunction::Numeric(NumericFunction::Round) => match args.len() {
                1 => Expr::cust_with_exprs("round(($1)::numeric, 0)", [num(self, 0)?]),
                _ => Expr::cust_with_exprs(
                    "round(($1)::numeric, $2)",
                    [num(self, 0)?, bounded_int4(num(self, 1)?)],
                ),
            },
            // Date/time functions: the exact string formats of QUERY master03
            // §Date and time functions.
            BuiltinFunction::DateTime(DateTimeFunction::CurrentDate) => {
                Expr::cust("to_char(now(), 'YYYY-MM-DD')")
            }
            BuiltinFunction::DateTime(DateTimeFunction::CurrentTime) => {
                Expr::cust("to_char(now(), 'HH24:MI:SS')")
            }
            BuiltinFunction::DateTime(
                DateTimeFunction::CurrentDateTime | DateTimeFunction::Now,
            ) => Expr::cust("to_char(now(), 'YYYY-MM-DD\"T\"HH24:MI:SS.MSTZH:TZM')"),
            BuiltinFunction::DateTime(DateTimeFunction::CurrentTimezone) => {
                Expr::cust("to_char(now(), 'TZH:TZM')")
            }
        })
    }
}
