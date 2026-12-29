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
//! columns, however many tables it is read from.
//!
//! A whole object that can stand below the root of its version is equal to
//! another by its content ([`super::content`]), and its cell is the place it is
//! read from. So a statement with one numbers the distinct places in a window of
//! the rows whose content is the same, read once for each, and keeps the first:
//!
//! `SELECT <cells>, <keys>, <versions> FROM (SELECT *, row_number() OVER "same" AS
//! "place", array_agg(<version>) OVER "same" … FROM (SELECT *, <content> FROM
//! (SELECT DISTINCT …) AS "dr") AS "dr" WINDOW "same" AS (PARTITION BY <content>
//! ORDER BY <keys>, <cells> ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED
//! FOLLOWING)) AS "dc" WHERE "place" = 1`.
//!
//! The version of every row of the window goes with the one kept, for the access
//! record ([`super::served`]). One window with one frame is one sort, and its arrays
//! are gathered once. No openEHR spec governs the SQL shape: our own design.

use std::borrow::Cow;

use sea_query::extension::postgres::PgFunc;
use sea_query::{
    Asterisk, Expr, ExprTrait as _, Frame, FrameType, Order, OverStatement as _, Query,
    SelectStatement, WindowStatement,
};

use super::expr::{derived_col, iden, name};
use super::served::folded;
use super::{Builder, CellKind, ColumnSpec};

/// The alias of the statement whose rows are distinct with their sort keys.
const ROWS: &str = "dr";

/// The alias of the one row kept for each set of cells.
const CELLS: &str = "dc";

/// The window of the rows whose objects are the same.
const SAME: &str = "same";

/// The column that numbers the rows of a [`SAME`] window from 1.
const PLACE: &str = "place";

impl Builder<'_> {
    /// Keeps one of the rows whose `columns` are equal, when the query asks for
    /// distinct rows. The sort keys `keys` are on the statement before it is
    /// called and the page is not; the columns that break their ties are added
    /// to them. Returns the columns its rows show, when it has others for the access
    /// record alone.
    pub(super) fn drop_duplicates(
        &mut self,
        columns: &[ColumnSpec],
        keys: &mut Vec<(String, bool)>,
    ) -> Option<Vec<Cow<'static, str>>> {
        if !self.ir.distinct {
            return None;
        }
        self.q.distinct();
        if columns
            .iter()
            .any(|column| column.kind == CellKind::DistinctObject)
        {
            return Some(self.drop_equal_objects(columns, keys));
        }
        if keys.is_empty() {
            return None;
        }
        let cells = cells_of(columns);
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
        None
    }

    /// [`Self::drop_duplicates`] for a statement with a
    /// [`CellKind::DistinctObject`], sorted by `keys` or not at all.
    fn drop_equal_objects(
        &mut self,
        columns: &[ColumnSpec],
        keys: &mut Vec<(String, bool)>,
    ) -> Vec<Cow<'static, str>> {
        let mut rows = self.q.take();
        rows.clear_order_by();
        let mut read = Query::select();
        read.column(Asterisk);
        let mut compared: Vec<(String, bool)> = Vec::with_capacity(columns.len());
        let mut versions: Vec<&String> = Vec::new();
        for (at, column) in columns.iter().enumerate() {
            let place = column.sql_cols.as_slice();
            if let (CellKind::DistinctObject, [vo_id, sys_version, num, ..]) = (&column.kind, place)
            {
                let content = format!("same{at}");
                read.expr_as(
                    self.located_content(
                        [vo_id, sys_version, num].map(|cell| derived_col(ROWS, cell)),
                    ),
                    iden(&content),
                );
                compared.push((content, true));
                versions.extend([vo_id, sys_version]);
            } else {
                compared.extend(place.iter().map(|cell| (cell.clone(), true)));
            }
        }
        read.from_subquery(rows, iden(ROWS));
        let cells = cells_of(columns);
        let mut same = WindowStatement::new();
        same.partition_by_columns(compared.iter().map(|(cell, _)| iden(cell)));
        for (key, ascending) in keys.iter().chain(&cells) {
            same.order_by(iden(key), direction(*ascending));
        }
        same.frame_between(
            FrameType::Rows,
            Frame::UnboundedPreceding,
            Frame::UnboundedFollowing,
        );
        let mut placed = Query::select();
        placed.column(Asterisk).expr_window_name_as(
            Expr::cust("row_number()"),
            iden(SAME),
            iden(PLACE),
        );
        let served: Vec<Cow<'static, str>> = cells
            .iter()
            .chain(keys.iter())
            .map(|(cell, _)| name(cell))
            .collect();
        for cell in &served {
            self.q.column(iden(cell));
        }
        for of in versions {
            let all = folded(of);
            placed.expr_window_name_as(
                PgFunc::array_agg(Expr::col(iden(of))),
                iden(SAME),
                iden(&all),
            );
            self.q.column(iden(&all));
        }
        placed
            .from_subquery(read, iden(ROWS))
            .window(iden(SAME), same);
        self.q
            .from_subquery(placed, iden(CELLS))
            .and_where(Expr::col(iden(PLACE)).eq(Expr::cust("1")));
        if !keys.is_empty() {
            keys.extend(cells);
            order_by(&mut self.q, keys);
        }
        served
    }
}

/// The output columns of the cells `columns`, each ascending.
fn cells_of(columns: &[ColumnSpec]) -> Vec<(String, bool)> {
    columns
        .iter()
        .flat_map(|column| &column.sql_cols)
        .map(|cell| (cell.clone(), true))
        .collect()
}

/// Orders `statement` by the output columns `keys`, each with whether it
/// ascends.
fn order_by(statement: &mut SelectStatement, keys: &[(String, bool)]) {
    for (key, ascending) in keys {
        statement.order_by(iden(key), direction(*ascending));
    }
}

/// The order of a key that `ascends` or not.
fn direction(ascends: bool) -> Order {
    if ascends { Order::Asc } else { Order::Desc }
}
