// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The numbers a statement over the population states in its text instead of
//! binding them, so PostgreSQL plans it once a connection.
//!
//! A generic plan does not know a bound `LIMIT` and is costed for a tenth of the
//! rows below it (PostgreSQL, `preprocess_limit`). The text therefore states the
//! `OFFSET 0` of each fence, the number 0 of a root node, and the `LIMIT` when it is one of `PAGES`, each of
//! which is a statement of its own on a connection. Two kinds of statement state a
//! `LIMIT`: the page [`super::newest`] walks, and one that binds no value that
//! decides its plan (`names_all`), which then has the plan for its values. Beside
//! a bound value the guess for the `LIMIT` is what keeps PostgreSQL from a plan that
//! walks the store for a rare one, so the `LIMIT` stays bound there (#8870).
//!
//! Any other `LIMIT`, and a page behind an `OFFSET`, binds its numbers, so what a
//! client sends never decides how many statements a connection holds. No openEHR
//! spec governs the planning of a statement: our own design.

use std::fmt::{Display, Formatter, Result, Write};

use sea_query::{QueryBuilder, SqlWriter, SqlWriterValues, Value, Values};

use super::SqlCtx;
use super::newest::Walk;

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

/// Whether a statement that binds `values` states all that decides its plan: it
/// binds nothing but its paging.
pub(super) fn names_all(values: &Values) -> bool {
    values
        .0
        .iter()
        .all(|value| matches!(value, Value::BigUnsigned(_)))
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
    /// Nothing written yet of a statement over the population, which states its page
    /// when it walks `walk`; `None` for one of named EHRs, which binds every number.
    pub(super) fn of(walk: Option<&Walk>, ctx: &SqlCtx) -> Option<Self> {
        ctx.ehr_ids
            .is_empty()
            .then(|| Self::stating(walk.and_then(|_| page(ctx))))
    }

    /// Nothing written yet of a statement that states the page size `size`.
    pub(super) fn sized(size: u64) -> Self {
        Self::stating(Some(size))
    }

    fn stating(page: Option<u64>) -> Self {
        Self {
            bound: SqlWriterValues::new("$", true),
            page,
            limits: false,
        }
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
            // The number of a root node, which is an `i32` of ours; AQL binds its own as `i64`.
            Value::BigUnsigned(Some(0)) | Value::Int(Some(0)) => true,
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
