// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The numbers of our own that the page [`super::newest`] walks states in its
//! text instead of binding them, so PostgreSQL plans it once a connection.
//!
//! A generic plan does not know a bound `LIMIT` and is costed for a tenth of the
//! rows below it (PostgreSQL, `preprocess_limit`). For a walk that ends with its
//! page that is many times the plan for the value, so PostgreSQL would plan the
//! statement again on every call. The text therefore states the `LIMIT` when it is
//! one of [`PAGES`], each of which is a statement of its own on a connection, and
//! the `OFFSET 0` of each fence. Any other `LIMIT`, and a page behind an `OFFSET`,
//! binds its numbers and is planned for them, so what a client sends never decides
//! how many statements a connection holds.
//!
//! No openEHR spec governs the planning of a statement: our own design.

use std::fmt::{Display, Formatter, Result, Write};

use sea_query::{QueryBuilder, SqlWriter, SqlWriterValues, Value, Values};

use super::SqlCtx;
use super::newest::Walk;
use crate::aql::ir::QueryIr;

/// The page sizes a statement states, the ones applications page by.
const PAGES: [u64; 8] = [5, 10, 20, 25, 50, 100, 200, 500];

/// What sea-query writes ahead of the value of a `LIMIT`.
const LIMIT: &str = " LIMIT ";

/// The `LIMIT` a page of `ir` states when it walks the start times, which its
/// statement shape is keyed by; `None` when it binds it. It asks only what costs
/// nothing to ask, so a page that does not walk after all is keyed by its size too.
pub(super) fn page(ir: &QueryIr, ctx: &SqlCtx) -> Option<u64> {
    if ir.order_by.is_empty()
        || ir.filter.is_some()
        || !ctx.ehr_ids.is_empty()
        || ctx.offset.is_some_and(|offset| offset > 0)
    {
        return None;
    }
    let limit = u64::try_from(ctx.limit?).ok()?;
    PAGES.into_iter().find(|size| *size == limit)
}

/// The writer of a statement that states its [`page`] and every `OFFSET 0`, and
/// binds each other value.
#[derive(Debug)]
pub(super) struct Numbered {
    bound: SqlWriterValues,
    page: Option<u64>,
    /// Whether the next value is that of a `LIMIT`.
    limits: bool,
}

impl Numbered {
    /// Nothing written yet of the statement of `ir` that walks `walk`; `None` for one
    /// that walks no start times, which binds every number.
    pub(super) fn of(walk: Option<&Walk>, ir: &QueryIr, ctx: &SqlCtx) -> Option<Self> {
        walk.map(|_| Self {
            bound: SqlWriterValues::new("$", true),
            page: page(ir, ctx),
            limits: false,
        })
    }

    /// The text and the bound values.
    pub(super) fn into_parts(self) -> (String, Values) {
        self.bound.into_parts()
    }
}

impl Write for Numbered {
    fn write_str(&mut self, piece: &str) -> Result {
        self.limits = piece == LIMIT;
        self.bound.write_str(piece)
    }
}

impl Display for Numbered {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        self.bound.fmt(f)
    }
}

impl SqlWriter for Numbered {
    fn push_param<T: QueryBuilder>(&mut self, value: Value, query_builder: &T) {
        let ours = match value {
            Value::BigUnsigned(Some(number)) if self.limits => self.page == Some(number),
            Value::BigUnsigned(number) => number == Some(0),
            _ => false,
        };
        self.limits = false;
        if ours {
            // NOTE: Rust std `impl Write for String`, writing to a `String` never fails.
            let _ = query_builder.write_value(&mut self.bound, &value);
        } else {
            self.bound.push_param(value, query_builder);
        }
    }

    fn as_writer(&mut self) -> &mut dyn Write {
        self
    }
}
