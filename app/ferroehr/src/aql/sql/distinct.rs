// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `SELECT DISTINCT`, with an `ORDER BY` too (QUERY master03 §DISTINCT, §ORDER
//! BY).
//!
//! Rows are distinct over their cells alone. A sort key is no part of that: two
//! equal cells may have different keys, as the text `2026-06-01` of a `DV_DATE`
//! and of a `DV_TEXT` has. So a sorted statement is wrapped twice:
//!
//! `SELECT * FROM (SELECT DISTINCT ON (<cells>) * FROM (SELECT DISTINCT
//! <cells>, <keys> …) AS "dr" ORDER BY <cells>, <keys>) AS "dc" ORDER BY
//! <keys>, <cells>`, then the page.
//!
//! The inner one drops the repeated rows as a `DISTINCT` without an order does,
//! so the two around it sort distinct rows only. Of the rows with the same cells
//! the first in the order asked for stays, and rows whose keys tie follow their
//! cells: the order is total, and the pages of `LIMIT` and `OFFSET` neither
//! repeat nor skip a row. Outside the inner statement a cell is its output
//! columns, however many tables it is read from. No openEHR spec governs the SQL
//! shape: our own design.

use sea_query::{Asterisk, Order, Query, SelectStatement};

use super::expr::iden;
use super::{Builder, ColumnSpec};

/// The alias of the statement whose rows are distinct with their sort keys.
const ROWS: &str = "dr";

/// The alias of the one row kept for each set of cells.
const CELLS: &str = "dc";

impl Builder<'_> {
    /// Keeps one of the rows whose `columns` are equal, when the query asks for
    /// distinct rows. The sort keys `keys` are on the statement before it is
    /// called and the page is not; the columns that break their ties are added
    /// to them.
    pub(super) fn drop_duplicates(
        &mut self,
        columns: &[ColumnSpec],
        keys: &mut Vec<(String, bool)>,
    ) {
        if !self.ir.distinct {
            return;
        }
        self.q.distinct();
        if keys.is_empty() {
            return;
        }
        let cells: Vec<(String, bool)> = columns
            .iter()
            .flat_map(|column| &column.sql_cols)
            .map(|cell| (cell.clone(), true))
            .collect();
        let mut rows = self.q.take();
        rows.clear_order_by();
        let mut kept = Query::select();
        kept.distinct_on(cells.iter().map(|(cell, _)| iden(cell)))
            .column(Asterisk)
            .from_subquery(rows, iden(ROWS));
        order_by(&mut kept, &cells);
        order_by(&mut kept, keys);
        keys.extend(cells);
        self.q.column(Asterisk).from_subquery(kept, iden(CELLS));
        order_by(&mut self.q, keys);
    }
}

/// Orders `statement` by the output columns `keys`, each with whether it
/// ascends.
fn order_by(statement: &mut SelectStatement, keys: &[(String, bool)]) {
    for (key, ascending) in keys {
        let order = if *ascending { Order::Asc } else { Order::Desc };
        statement.order_by(iden(key), order);
    }
}
