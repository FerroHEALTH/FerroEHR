// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `SELECT DISTINCT`, with an `ORDER BY` too (QUERY master03 §DISTINCT, §ORDER
//! BY).
//!
//! PostgreSQL orders the rows of a `DISTINCT` by its output columns alone, and
//! the jsonb order of a cell is no order of values. So each sort key is an
//! output column beside the cells ([`super::ORDER_KEY_PREFIX`]). A key is read
//! off the value its cell shows, so rows of equal cells have equal keys and the
//! keys keep no duplicate. Rows whose keys tie follow their cells, so the order
//! is total and the pages of `LIMIT` and `OFFSET` neither repeat nor skip a
//! row. No openEHR spec governs the SQL shape: our own design.

use sea_query::Order;

use super::expr::iden;
use super::{Builder, ColumnSpec};

impl Builder<'_> {
    /// Keeps one of the rows whose `columns` are equal, when the query asks for
    /// distinct rows. The sort keys `keys` are on the statement before it is
    /// called.
    pub(super) fn drop_duplicates(&mut self, columns: &[ColumnSpec], keys: &[(String, bool)]) {
        if !self.ir.distinct {
            return;
        }
        self.q.distinct();
        if keys.is_empty() {
            return;
        }
        for column in columns.iter().flat_map(|column| &column.sql_cols) {
            self.q.order_by(iden(column), Order::Asc);
        }
    }
}
