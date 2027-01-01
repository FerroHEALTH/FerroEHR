// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The numbers a statement over the population states in its text instead of
//! binding them, so PostgreSQL plans it once a connection.
//!
//! A generic plan does not know a bound `LIMIT` and is costed for a tenth of the
//! rows below it (PostgreSQL, `preprocess_limit`). The text therefore states the
//! `OFFSET 0` of each fence and the `LIMIT` when it is one of `PAGES`, each of which is
//! a statement of its own on a connection. Two kinds of statement state a `LIMIT`: the
//! page [`super::newest`] walks, and one that binds nothing else of the request, which
//! then states the other numbers of ours too and has the plan for its values. Beside a
//! bound value, in any other order and for the archetype of a whole object the guess for
//! the `LIMIT` is the better plan, so the `LIMIT` stays bound there (#8870).
//!
//! Any other `LIMIT`, and a page behind an `OFFSET`, binds its numbers, so what a
//! client sends never decides how many statements a connection holds. No openEHR
//! spec governs the planning of a statement: our own design.

use std::fmt::{Display, Formatter, Result, Write};
use std::ops::Range;

use sea_query::{QueryBuilder, SqlWriter, Value, Values};
use sea_query_sqlx::SqlxValues;

use super::from::is_vo_root_type;
use super::range::names_archetype;
use super::{Builder, SqlCtx};
use crate::aql::ir::{QueryIr, Source};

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

/// The writer of a statement that states its [`page`] and every `OFFSET 0`, and
/// binds each other value.
#[derive(Debug)]
pub(super) struct Numbered {
    sql: String,
    values: Vec<Value>,
    page: Option<u64>,
    /// Whether the page walks the start times, and states its size whatever it binds.
    walks: bool,
    /// Whether the next value is that of a `LIMIT`.
    limits: bool,
    /// Whether the text binds the size of the page.
    sized: bool,
    /// Where the text binds a number it may state, and the number.
    numbers: Vec<(Range<usize>, u64)>,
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

impl Builder<'_> {
    /// The writer of this statement, nothing written yet; `None` for one that binds
    /// every number: a statement of named EHRs, and one whose kept plan guesses
    /// ([`Builder::kept_plan_guesses`]).
    pub(super) fn numbers(&self) -> Option<Numbered> {
        let stated = self.ctx.ehr_ids.is_empty() && !self.kept_plan_guesses();
        let walks = self.newest.is_some();
        stated.then(|| Numbered {
            sql: String::with_capacity(256),
            values: Vec::new(),
            page: page(self.ctx).filter(|_| walks || states_page(self.ir)),
            walks,
            limits: false,
            sized: false,
            numbers: Vec::new(),
        })
    }
}

impl Numbered {
    /// The statement, which states the size of its page and the numbers of ours when it
    /// binds nothing else.
    pub(super) fn finish(mut self) -> Written {
        let sized = self.sized && self.numbers.len() == self.values.len();
        if sized {
            for (place, number) in self.numbers.into_iter().rev() {
                self.sql.replace_range(place, &number.to_string());
            }
            self.values.clear();
        }
        Written {
            sql: self.sql,
            values: SqlxValues(Values(self.values)),
            sized,
        }
    }
}

/// Whether a page of `ir` that walks no start times may state its size: it is in no
/// order, and no source names the archetype of a whole object.
fn states_page(ir: &QueryIr) -> bool {
    ir.order_by.is_empty()
        && !ir.sources.iter().any(|source| {
            matches!(source, Source::Rm(rm) if names_archetype(rm.constraint.archetype.as_ref())
                && rm.rm_type.names().iter().any(|name| is_vo_root_type(name)))
        })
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
        let size = self.page.filter(|size| limits && value == (*size).into());
        // NOTE: Rust std `impl Write for String`, writing to a `String` never fails.
        if (!limits && value == Value::BigUnsigned(Some(0))) || (size.is_some() && self.walks) {
            let _ = query_builder.write_value(&mut self.sql, &value);
            return;
        }
        self.sized |= size.is_some();
        // The number of a root node and the 1 an `EXISTS` selects are each an `i32` of ours;
        // AQL binds its own as `i64`.
        let number = size.or(match value {
            Value::Int(Some(ours @ (0 | 1))) => Some(ours.unsigned_abs().into()),
            _ => None,
        });
        let from = self.sql.len();
        self.values.push(value);
        let _ = write!(self.sql, "${}", self.values.len());
        if let Some(number) = number {
            self.numbers.push((from..self.sql.len(), number));
        }
    }

    fn as_writer(&mut self) -> &mut dyn Write {
        self
    }
}
