// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The four numeric Foundation Types at run time, at the sizes BASE
//! `foundation_types` gives them (`master03-primitive_types.adoc` §Overview):
//! `Integer` 32-bit, `Integer64` 64-bit, `Real` 32-bit and `Double` 64-bit.
//!
//! Two operands of different types meet at the wider one, in the promotion
//! order `Integer` < `Integer64` < `Real` < `Double` the type checker uses,
//! so the evaluator's result type is the one the checker gives.

use std::cmp::Ordering;

use crate::v1_1::el::eval::error;
use crate::v1_1::el::value::{ElEvalError, ElEvalErrorKind, ElValue};

/// A numeric value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Number {
    /// A BASE `Integer`.
    Integer(i32),
    /// A BASE `Integer64`.
    Integer64(i64),
    /// A BASE `Real`, IEEE 754 binary32.
    Real(f32),
    /// A BASE `Double`, IEEE 754 binary64.
    Double(f64),
}

/// An arithmetic operation on two numbers of one type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arithmetic {
    Add,
    Subtract,
    Multiply,
}

impl Number {
    /// The number `value` holds, `None` when it is no number.
    pub(super) fn of(value: &ElValue) -> Option<Self> {
        match value {
            ElValue::Integer(x) => Some(Self::Integer(*x)),
            ElValue::Integer64(x) => Some(Self::Integer64(*x)),
            ElValue::Real(x) => Some(Self::Real(*x)),
            ElValue::Double(x) => Some(Self::Double(*x)),
            _ => None,
        }
    }

    /// The value this number is.
    pub(super) fn value(self) -> ElValue {
        match self {
            Self::Integer(x) => ElValue::Integer(x),
            Self::Integer64(x) => ElValue::Integer64(x),
            Self::Real(x) => ElValue::Real(x),
            Self::Double(x) => ElValue::Double(x),
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Integer(_) => 0,
            Self::Integer64(_) => 1,
            Self::Real(_) => 2,
            Self::Double(_) => 3,
        }
    }

    /// The integer this number is, `None` for a real.
    fn integral(self) -> Option<i64> {
        match self {
            Self::Integer(x) => Some(i64::from(x)),
            Self::Integer64(x) => Some(x),
            Self::Real(_) | Self::Double(_) => None,
        }
    }

    /// This number as a `Double`, rounded once.
    pub(super) fn double(self, at: usize) -> Result<f64, ElEvalError> {
        match self {
            Self::Integer(x) => Ok(f64::from(x)),
            Self::Integer64(x) => double_of(x, at),
            Self::Real(x) => Ok(f64::from(x)),
            Self::Double(x) => Ok(x),
        }
    }

    /// This number as a `Real`, rounded once.
    fn real(self, at: usize) -> Result<f32, ElEvalError> {
        match self {
            Self::Integer(x) => Ok(real_of_integer(i64::from(x))),
            Self::Integer64(x) => Ok(real_of_integer(x)),
            Self::Real(x) => Ok(x),
            Self::Double(x) => real_of_double(x)
                .ok_or_else(|| error(at, ElEvalErrorKind::NotFinite { operator: "Real" })),
        }
    }

    /// `self` and `other` promoted to the wider of their two types.
    fn promote(self, other: Self, at: usize) -> Result<(Self, Self), ElEvalError> {
        let widen = |n: Self, rank: u8| -> Result<Self, ElEvalError> {
            Ok(match rank {
                0 => n,
                1 => match n {
                    Self::Integer(x) => Self::Integer64(i64::from(x)),
                    wide => wide,
                },
                2 => Self::Real(n.real(at)?),
                _ => Self::Double(n.double(at)?),
            })
        };
        let rank = self.rank().max(other.rank());
        Ok((widen(self, rank)?, widen(other, rank)?))
    }

    /// BASE `add`, `subtract` or `multiply` at the wider type.
    ///
    /// NOTE: FerroTASK #265: an integer result outside 32 or 64 bits
    /// and a non-finite real are typed errors.
    pub(super) fn arithmetic(
        self,
        operation: Arithmetic,
        other: Self,
        symbol: &'static str,
        at: usize,
    ) -> Result<Self, ElEvalError> {
        let overflow = || error(at, ElEvalErrorKind::Overflow { operator: symbol });
        Ok(match self.promote(other, at)? {
            (Self::Integer(x), Self::Integer(y)) => Self::Integer(
                match operation {
                    Arithmetic::Add => x.checked_add(y),
                    Arithmetic::Subtract => x.checked_sub(y),
                    Arithmetic::Multiply => x.checked_mul(y),
                }
                .ok_or_else(overflow)?,
            ),
            (Self::Integer64(x), Self::Integer64(y)) => Self::Integer64(
                match operation {
                    Arithmetic::Add => x.checked_add(y),
                    Arithmetic::Subtract => x.checked_sub(y),
                    Arithmetic::Multiply => x.checked_mul(y),
                }
                .ok_or_else(overflow)?,
            ),
            (Self::Real(x), Self::Real(y)) => Self::Real(finite_real(
                match operation {
                    Arithmetic::Add => x + y,
                    Arithmetic::Subtract => x - y,
                    Arithmetic::Multiply => x * y,
                },
                symbol,
                at,
            )?),
            (x, y) => {
                let (x, y) = (x.double(at)?, y.double(at)?);
                Self::Double(finite(
                    match operation {
                        Arithmetic::Add => x + y,
                        Arithmetic::Subtract => x - y,
                        Arithmetic::Multiply => x * y,
                    },
                    symbol,
                    at,
                )?)
            }
        })
    }

    /// BASE `Integer.modulo` and `Integer64.modulo` at the wider type, `None`
    /// for a real operand.
    ///
    /// NOTE: FerroTASK #264: the remainder is Euclidean, never negative.
    pub(super) fn modulo(
        self,
        other: Self,
        symbol: &'static str,
        at: usize,
    ) -> Result<Option<Self>, ElEvalError> {
        if other.integral() == Some(0) {
            return Err(error(
                at,
                ElEvalErrorKind::DivisionByZero { operator: symbol },
            ));
        }
        let overflow = || error(at, ElEvalErrorKind::Overflow { operator: symbol });
        Ok(match self.promote(other, at)? {
            (Self::Integer(x), Self::Integer(y)) => {
                Some(Self::Integer(x.checked_rem_euclid(y).ok_or_else(overflow)?))
            }
            (Self::Integer64(x), Self::Integer64(y)) => Some(Self::Integer64(
                x.checked_rem_euclid(y).ok_or_else(overflow)?,
            )),
            _ => None,
        })
    }

    /// Two numbers by value, whatever their types: two integers exactly, any
    /// other pair as `Double`s.
    pub(super) fn compare(self, other: Self) -> Option<Ordering> {
        match (self.integral(), other.integral()) {
            (Some(x), Some(y)) => Some(x.cmp(&y)),
            _ => self.double(0).ok()?.partial_cmp(&other.double(0).ok()?),
        }
    }
}

/// The `Double` nearest to `value`, rounded once: the high 32 bits scale
/// exactly by 2^32 and the low 32 bits add with one rounding.
pub(super) fn double_of(value: i64, at: usize) -> Result<f64, ElEvalError> {
    let high = i32::try_from(value >> 32);
    let low = u32::try_from(value & 0xFFFF_FFFF);
    match (high, low) {
        (Ok(high), Ok(low)) => Ok(f64::from(high) * 4_294_967_296.0 + f64::from(low)),
        _ => Err(error(at, ElEvalErrorKind::Overflow { operator: "Double" })),
    }
}

/// The `Real` nearest to an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an i64 to f32 `as` rounds to nearest and is always finite, the promotion BASE Integer to Real means"
)]
fn real_of_integer(value: i64) -> f32 {
    value as f32
}

/// The `Real` nearest to a `Double`, `None` when it is outside the `Real`
/// range or not finite.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "an f64 to f32 `as` rounds to nearest; a result outside the binary32 range is refused below"
)]
pub(super) fn real_of_double(value: f64) -> Option<f32> {
    let narrowed = value as f32;
    narrowed.is_finite().then_some(narrowed)
}

/// Refuses an infinite or `NaN` `Double`.
pub(super) fn finite(value: f64, operator: &'static str, at: usize) -> Result<f64, ElEvalError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(error(at, ElEvalErrorKind::NotFinite { operator }))
    }
}

/// Refuses an infinite or `NaN` `Real`.
fn finite_real(value: f32, operator: &'static str, at: usize) -> Result<f32, ElEvalError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(error(at, ElEvalErrorKind::NotFinite { operator }))
    }
}
