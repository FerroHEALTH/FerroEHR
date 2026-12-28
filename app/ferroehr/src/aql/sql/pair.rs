// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two paths compared with each other, by the class both may have
//! ([`super::class`]): the one comparison of two paths in `WHERE` and in a
//! predicate.

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait as _};

use crate::aql::error::AqlError;
use crate::aql::ir::Coercion;

use super::ValueMode;
use super::class::{self, Key, Side, Truth};
use super::expr::binoper;
use super::partner::{Partner, by_class};

/// The side of the operator a path stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum At {
    /// Before it.
    Left,
    /// After it.
    Right,
}

/// The comparison `left op right`, `read` giving the value of the path on a
/// side in a mode.
///
/// # Errors
/// The error of `read`.
pub(super) fn compare_paths(
    left: Side<'_>,
    op: CompOp,
    right: Side<'_>,
    mut read: impl FnMut(At, ValueMode) -> Result<Expr, AqlError>,
) -> Result<Expr, AqlError> {
    let Some(readings) = class::shared_readings(left, right) else {
        let mode = ValueMode::Value(left.coercion);
        return Ok(read(At::Left, mode)?.binary(binoper(op), read(At::Right, mode)?));
    };
    let mut tests = Vec::with_capacity(readings.len() + 2);
    for shared in readings {
        let test = read(At::Left, shared.left)?.binary(binoper(op), read(At::Right, shared.right)?);
        tests.push(if shared.measured {
            let measure = ValueMode::Raw(Key::Measure);
            class::where_comparable(read(At::Left, measure)?, read(At::Right, measure)?, test)
        } else {
            test
        });
    }
    tests.extend(date_beside_text(
        (At::Left, left),
        op,
        (At::Right, right),
        &mut read,
    )?);
    tests.extend(date_beside_text(
        (At::Right, right),
        op,
        (At::Left, left),
        &mut read,
    )?);
    Ok(by_class(tests))
}

/// The comparison of the date/times of `dated` with the strings of `texts`,
/// each as the literal of it would compare; `None` where no row has such a
/// pair.
///
/// # Errors
/// The error of `read`.
fn date_beside_text(
    (at, dated): (At, Side<'_>),
    op: CompOp,
    (other, texts): (At, Side<'_>),
    read: &mut impl FnMut(At, ValueMode) -> Result<Expr, AqlError>,
) -> Result<Option<Expr>, AqlError> {
    let kinds = class::date_kinds(dated);
    let Some(mode) = class::strings(texts).filter(|_| !kinds.is_empty()) else {
        return Ok(None);
    };
    let text = read(other, mode)?;
    let partner = Partner::of_dates(text, dated, kinds);
    let typed = dated.coercion == Coercion::Temporal;
    partner
        .compare(op, at == At::Left, Truth::Three, |key| {
            let mode = match (typed, key) {
                (false, key) => ValueMode::Raw(key),
                (true, Key::Text(_)) => ValueMode::Value(Coercion::Text),
                (true, _) => ValueMode::Value(Coercion::Temporal),
            };
            read(at, mode)
        })
        .map(Some)
}
