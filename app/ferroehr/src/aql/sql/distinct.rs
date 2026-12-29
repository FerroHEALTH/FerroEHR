//.take_while(|most| SPDX-FileCopyrightText: Cadasto B.V.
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
//! record ([`super::served`]), those of the plain values beside an object too. One
//! window with one frame is one sort, and its arrays are gathered once. A page that no
//! order asks for reads the first of the distinct places alone while that fills it
//! ([`first_reads`]). No openEHR spec governs the SQL shape: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;

use sea_query::extension::postgres::PgFunc;
use sea_query::{
    Asterisk, Expr, ExprTrait as _, Frame, FrameType, Order, OverStatement as _, Query,
    SelectStatement, WindowStatement,
};

use super::expr::{col, derived_col, iden, name};
use super::served::folded;
use super::{Builder, CellKind, ColumnSpec, PreparedQuery, SqlCtx, references, stored_time};
use crate::aql::error::AqlError;
use crate::aql::ir::{Params, PathTarget, QueryIr};
use crate::db::iden::VersionRow;

/// The alias of the statement whose rows are distinct with their sort keys.
const ROWS: &str = "dr";

/// The alias of the one row kept for each set of cells.
const CELLS: &str = "dc";

/// The window of the rows whose objects are the same.
const SAME: &str = "same";

/// The column that numbers the rows of a [`SAME`] window from 1.
const PLACE: &str = "place";

/// The column that says how many distinct rows a statement read that reads the first
/// of them alone ([`first_reads`]).
pub const ROWS_READ: &str = "rows_read";

/// Which rows a page of a statement is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRead {
    /// Every row the query matches.
    Whole,
    /// The first of them while they fill it ([`first_reads`]).
    FirstRows,
}

impl PageRead {
    /// That of `ir`, whose statement folds its rows where it hides columns from them: a
    /// `DISTINCT` shows `visible` ones for no other reason.
    pub(super) fn of(ir: &QueryIr, visible: Option<&[Cow<'static, str>]>) -> Self {
        if ir.distinct && visible.is_some() {
            Self::FirstRows
        } else {
            Self::Whole
        }
    }
}

/// The rows a page of one row reads first.
const FIRST_READ: i64 = 10;

/// How many times more rows each further read takes.
const NEXT_READ: i64 = 16;

/// The most rows a statement reads of what may be more: past them the whole is read.
const MOST_READ: i64 = 32_768;

/// How many distinct rows each attempt at a page reads, before their objects are
/// compared.
///
/// A page of `ir` that no order asks for is full once it has enough objects that
/// differ, wherever they stand (QUERY master03 §LIMIT, "deterministic behavior requires
/// that the `ORDER BY` clause is also used"). Empty where the whole has to be read. No
/// openEHR spec governs the numbers: our own design.
pub fn first_reads(ir: &QueryIr, ctx: &SqlCtx) -> impl Iterator<Item = i64> + use<> {
    let page = ctx
        .limit
        .filter(|limit| *limit > 0 && ir.order_by.is_empty())
        .map(|limit| limit.saturating_add(ctx.offset.filter(|skipped| *skipped > 0).unwrap_or(0)));
    std::iter::successors(page.map(|rows| rows.saturating_mul(FIRST_READ)), |most| {
        most.checked_mul(NEXT_READ)
    })
    .take_while(|most| *most <= MOST_READ)
}

/// The statement that reads the first `most` distinct rows of `ir` alone.
///
/// It says how many there were ([`ROWS_READ`]). `ir` compares whole objects
/// ([`PageRead::FirstRows`]).
///
/// # Errors
/// As [`super::build`].
pub fn build_first(
    ir: &QueryIr,
    params: &Params,
    ctx: &SqlCtx,
    most: u64,
) -> Result<PreparedQuery, AqlError> {
    let ir = stored_time::exact(ir, params);
    let mut builder = Builder::new(&ir, params, ctx);
    builder.references = references();
    builder.read_most = Some(most);
    Builder::lower(builder)
}

impl Builder<'_> {
    /// Keeps one of the rows whose `columns` are equal, when the query asks for
    /// distinct rows. The sort keys `keys` are on the statement before it is
    /// called and the page is not; the columns that break their ties are added
    /// to them. `beside` names the versions of the values beside a whole object
    /// ([`Self::versions_beside_objects`]). Returns the columns its rows show, when it has
    /// others for the access record alone.
    pub(super) fn drop_duplicates(
        &mut self,
        columns: &[ColumnSpec],
        keys: &mut Vec<(String, bool)>,
        beside: &[(String, String)],
    ) -> Option<Vec<Cow<'static, str>>> {
        if !self.ir.distinct {
            return None;
        }
        self.q.distinct();
        if !beside.is_empty()
            || columns
                .iter()
                .any(|column| column.kind == CellKind::DistinctObject)
        {
            return Some(self.drop_equal_objects(columns, keys, beside));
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

    /// The versions the plain values of a `SELECT DISTINCT` are read from, where it
    /// selects a whole object beside them: a hidden column pair for each version no whole
    /// object names. A statement of values alone, or of one version, has none.
    pub(super) fn versions_beside_objects(
        &mut self,
        columns: &[ColumnSpec],
    ) -> Vec<(String, String)> {
        let whole =
            |kind: &CellKind| matches!(kind, CellKind::WholeObject | CellKind::DistinctObject);
        if !self.ir.distinct || !columns.iter().any(|column| whole(&column.kind)) {
            return Vec::new();
        }
        let (mut named, mut read) = (BTreeSet::new(), BTreeSet::new());
        for (column, spec) in self.ir.select.iter().zip(columns) {
            let into = if whole(&spec.kind) {
                &mut named
            } else {
                &mut read
            };
            column.value.for_each_path(&mut |path| {
                into.extend(self.version_read(path));
            });
        }
        let mut beside = Vec::new();
        for (at, version) in read.difference(&named).enumerate() {
            let pair = (format!("beside{at}_vo"), format!("beside{at}_sv"));
            self.q
                .expr_as(col(version, VersionRow::VoId), iden(&pair.0))
                .expr_as(col(version, VersionRow::SysVersion), iden(&pair.1));
            beside.push(pair);
        }
        beside
    }

    /// The alias of the version row `path` reads from; `None` for an attribute of an EHR.
    fn version_read(&self, path: &PathTarget) -> Option<String> {
        match path {
            PathTarget::Data(leaf) => self.version_alias_of(leaf.source.0),
            PathTarget::EhrStatus(leaf) => self.ehr_status_vo.get(&leaf.source.0).cloned(),
            PathTarget::Version { source, .. } => self.version_vo.get(&source.0).cloned(),
            PathTarget::Attestations { leaf, .. } => self.version_vo.get(&leaf.source.0).cloned(),
            PathTarget::Ehr { .. } => None,
        }
    }

    /// [`Self::drop_duplicates`] for a statement whose rows stand for several versions,
    /// sorted by `keys`, and by its cells where they tie or there are none.
    fn drop_equal_objects(
        &mut self,
        columns: &[ColumnSpec],
        keys: &mut Vec<(String, bool)>,
        beside: &[(String, String)],
    ) -> Vec<Cow<'static, str>> {
        let mut rows = self.q.take();
        rows.clear_order_by();
        let cells = cells_of(columns);
        if let Some(most) = self.read_most {
            // NOTE: our own design, the first rows by their places, so a longer read holds the shorter
            // one and the pages of a query follow on each other.
            order_by(&mut rows, &cells);
            for (vo_id, sys_version) in beside {
                rows.order_by(iden(vo_id), Order::Asc)
                    .order_by(iden(sys_version), Order::Asc);
            }
            rows.limit(most);
        }
        let mut read = Query::select();
        read.column(Asterisk);
        let mut compared: Vec<(String, bool)> = Vec::with_capacity(columns.len());
        let mut versions: Vec<&String> = beside.iter().flat_map(|(vo, sv)| [vo, sv]).collect();
        for (at, column) in columns.iter().enumerate() {
            let place = column.sql_cols.as_slice();
            if let (CellKind::DistinctObject, [vo_id, sys_version, num, num_cap]) =
                (&column.kind, place)
            {
                let content = format!("same{at}");
                read.expr_as(
                    self.located_content(
                        [vo_id, sys_version, num, num_cap].map(|cell| derived_col(ROWS, cell)),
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
        let mut served: Vec<Cow<'static, str>> = cells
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
        if self.read_most.is_some() {
            placed.expr_as(Expr::cust("count(*) OVER ()"), iden(ROWS_READ));
            self.q.column(iden(ROWS_READ));
            served.push(name(ROWS_READ));
        }
        placed
            .from_subquery(read, iden(ROWS))
            .window(iden(SAME), same);
        self.q
            .from_subquery(placed, iden(CELLS))
            .and_where(Expr::col(iden(PLACE)).eq(Expr::cust("1")));
        keys.extend(cells);
        order_by(&mut self.q, keys);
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
