// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The numbers a statement over the population states in its text instead of
//! binding them, so PostgreSQL plans it once a connection.
//!
//! A generic plan does not know a bound `LIMIT` and is costed for a tenth of the
//! rows below it (PostgreSQL, `preprocess_limit`). The text therefore states the
//! `OFFSET 0` of each fence, the number 0 of a root node, the 1 an `EXISTS` selects
//! and the `LIMIT` when it is one of `PAGES`, each of which is a statement of its own
//! on a connection. Two kinds of statement state a `LIMIT`: the page
//! [`super::newest`] walks, and one in no order that binds nothing else, which then
//! has the plan for its values. Beside a bound value, and in any other order, the
//! guess for the `LIMIT` is what keeps PostgreSQL from a plan that walks the store
//! for a rare one, so the `LIMIT` stays bound there (#8870).
//!
//! Any other `LIMIT`, and a page behind an `OFFSET`, binds its numbers, so what a
//! client sends never decides how many statements a connection holds. No openEHR
//! spec governs the planning of a statement: our own design.

use std::fmt::{Display, Formatter, Result, Write};
use std::ops::Range;

use sea_query::{QueryBuilder, SqlWriter, Value, Values};
use sea_query_sqlx::SqlxValues;

use super::SqlCtx;
use super::newest::Walk;
use crate::aql::ir::QueryIr;

/// The page sizes a statement states, the ones applications page by.
const PAGES: [u64; 8] = [5, 10, 20, 25, 50, 100, 200, 500];

/// What sea-query writes ahead of the value of a `LIMIT`.
const LIMIT: &str = " LIMIT ";

/// The `LIMIT` a page of the population may state, which its statement shape is
/// keyed by; `None` when it binds it. It asks only what costs nothing to ask, so a
/// page that binds its `LIMIT` after all is keyed by its size too.
pub(super) fn page(ctx: &SqlCtx) -> Option<u64> {
    if !ctx.ehr_ids.is_empty() || ctx.offset.is_some_and(|offset| offset > 0) {
        return None;
    }
    let limit = u64::try_from(ctx.limit?).ok()?;
    PAGES.into_iter().find(|size| *size == limit)
}

/// The writer of a statement that states its [`page`] and the numbers of our own,
/// and binds each other value.
#[derive(Debug)]
pub(super) struct Numbered {
    sql: String,
    values: Vec<Value>,
    page: Option<u64>,
    /// Whether the page walks the start times, and states its size whatever it binds.
    walks: bool,
    /// Whether the next value is that of a `LIMIT`.
    limits: bool,
    /// Where the text binds the size of the page.
    sizes: Vec<Range<usize>>,
}

/// A statement as it is rendered.
pub(super) struct Written {
    pub(super) sql: String,
    pub(super) values: SqlxValues,
    /// Whether the text states the size of a page that walks no start times.
    pub(super) sized: bool,
}

impl Written {
    /// A statement that binds every number.
    pub(super) fn bound((sql, values): (String, SqlxValues)) -> Self {
        Self {
            sql,
            values,
            sized: false,
        }
    }
}

impl Numbered {
    /// Nothing written yet of a statement over the population, whose page walks
    /// `walk`; `None` for one of named EHRs, which binds every number.
    pub(super) fn of(walk: Option<&Walk>, ir: &QueryIr, ctx: &SqlCtx) -> Option<Self> {
        ctx.ehr_ids.is_empty().then(|| Self {
            sql: String::with_capacity(256),
            values: Vec::new(),
            page: page(ctx).filter(|_| walk.is_some() || ir.order_by.is_empty()),
            walks: walk.is_some(),
            limits: false,
            sizes: Vec::new(),
        })
    }

    /// The statement, which states the size of its page when it binds nothing else.
    pub(super) fn finish(mut self) -> Written {
        let page = self
            .page
            .filter(|_| !self.sizes.is_empty() && self.sizes.len() == self.values.len());
        if let Some(size) = page {
            let size = size.to_string();
            for place in self.sizes.into_iter().rev() {
                self.sql.replace_range(place, &size);
            }
            self.values.clear();
        }
        Written {
            sql: self.sql,
            values: SqlxValues(Values(self.values)),
            sized: page.is_some(),
        }
    }
}

impl Write for Numbered {
    fn write_str(&mut self, piece: &str) -> Result {
        self.limits = piece == LIMIT;
        self.sql.write_str(piece)
    }
}

impl Display for Numbered {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(&self.sql)
    }
}

impl SqlWriter for Numbered {
    fn push_param<T: QueryBuilder>(&mut self, value: Value, query_builder: &T) {
        let limits = std::mem::take(&mut self.limits);
        let sizes = limits && self.page.is_some_and(|size| value == size.into());
        // The number of a root node and the 1 an `EXISTS` selects are each an `i32` of ours;
        // AQL binds its own as `i64`.
        let ours =
            !limits && matches!(value, Value::BigUnsigned(Some(0)) | Value::Int(Some(0 | 1)));
        // NOTE: Rust std `impl Write for String`, writing to a `String` never fails.
        if ours || (sizes && self.walks) {
            let _ = query_builder.write_value(&mut self.sql, &value);
            return;
        }
        let from = self.sql.len();
        self.values.push(value);
        let _ = write!(self.sql, "${}", self.values.len());
        if sizes {
            self.sizes.push(from..self.sql.len());
        }
    }

    fn as_writer(&mut self) -> &mut dyn Write {
        self
    }
}
