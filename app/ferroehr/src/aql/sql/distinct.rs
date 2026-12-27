// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `SELECT DISTINCT` with an `ORDER BY` (QUERY master03 §DISTINCT, §ORDER BY).
//!
//! PostgreSQL orders the rows of a `DISTINCT` by its output columns alone,
//! whose jsonb order is no order of values. So the rows are grouped by every
//! output column, which drops the same duplicates, and each group is ordered
//! by the key its equal rows share: the order the query has without
//! `DISTINCT`. Groups whose keys tie follow their output columns, so the order
//! is total and the pages of `LIMIT` and `OFFSET` neither repeat nor skip a
//! row. No openEHR spec governs the SQL shape: our own design.

use sea_query::{Expr, Func, Order};

use crate::aql::ir::{Coercion, EhrField, PathTarget};

use super::expr::{cast, iden};
use super::{Builder, ColumnSpec};

impl Builder<'_> {
    /// Keeps one of the rows whose `columns` are equal, when the query asks
    /// for distinct rows; an aggregate answers a single row in any case. The
    /// `ORDER BY` keys are on the statement before it is called.
    pub(super) fn drop_duplicates(&mut self, columns: &[ColumnSpec]) {
        if !self.ir.distinct {
            return;
        }
        if self.ir.order_by.is_empty() || self.ir.aggregates() {
            self.q.distinct();
            return;
        }
        for column in columns.iter().flat_map(|column| &column.sql_cols) {
            self.q.group_by_col(iden(column));
            self.q.order_by(iden(column), Order::Asc);
        }
    }
}

/// The sort key of a group of equal rows, whose rows give `key`: the first of
/// them in the direction `ascending`.
///
/// PostgreSQL has no `MIN` of a `uuid` and none of a `boolean`, so an EHR id
/// goes by its text, which sorts alike, and a Boolean by its number.
pub(super) fn group_key(path: &PathTarget, key: Expr, ascending: bool) -> Expr {
    let key = match path {
        PathTarget::Ehr {
            field: EhrField::EhrId | EhrField::Whole,
            ..
        } => cast(key, "text"),
        _ if path.coercion() == Coercion::Boolean => cast(key, "int4"),
        _ => key,
    };
    Expr::from(if ascending {
        Func::min(key)
    } else {
        Func::max(key)
    })
}
