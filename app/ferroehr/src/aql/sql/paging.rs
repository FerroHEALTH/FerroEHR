// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The page limit of a statement: bound, or written into its text.
//!
//! A statement shape is a named statement, and `PostgreSQL` keeps one plan for
//! it on a connection once that plan costs no more than planning each
//! execution anew (`PostgreSQL` 18, "PREPARE", Notes). A plan made without the
//! bound values takes a bound `LIMIT` for a tenth of the rows, so the kept
//! plan of a small page over a large store always looked dearer, and the page
//! was planned on every execution, which costs more than reading it (#8471).
//!
//! The limit is written where the query states no other value a plan is
//! estimated from ([`stated`]): the plan made once is then the plan each
//! execution would get. Everywhere else it stays bound, since there the
//! values decide the entry: a page of a rare archetype enters by the
//! archetype and one of a common archetype walks the order, and a plan kept
//! for both would read the store for the rare one. No openEHR spec governs
//! statement preparation: our own design.

use std::fmt::{self, Write as _};

use sea_query::{
    PostgresQueryBuilder, QueryBuilder, QueryStatementWriter, SqlWriter, Value, Values,
};
use sea_query_sqlx::SqlxValues;

use super::{SqlCtx, reaches_care};
use crate::aql::ir::{
    EhrConstraint, LeafPath, NodeConstraint, PathTarget, QueryIr, Source, VersionScope,
};

/// The limit the statement of `ir` writes into its text, `None` where it binds
/// one or has none: a population query with no `OFFSET`, no `WHERE` clause and
/// no predicate, for a caller who may read every EHR alike.
pub(super) fn stated(ir: &QueryIr, ctx: &SqlCtx) -> Option<u64> {
    let limit = u64::try_from(ctx.limit?).ok()?;
    let whole_population = ctx.ehr_ids.is_empty()
        && ctx.offset.is_none_or(|offset| offset <= 0)
        && ctx.caseload.is_none()
        && ctx.own_records.is_none()
        && ctx.composition_reads.every()
        && super::access::admits_alike(&ctx.ehr_access)
        && !reaches_care(ir);
    (whole_population && states_no_value(ir)).then_some(limit)
}

/// Whether no source, condition or path of `ir` compares with a value.
fn states_no_value(ir: &QueryIr) -> bool {
    let bare = ir.filter.is_none()
        && ir.sources.iter().all(|source| match source {
            Source::Ehr(ehr) => ehr.constraint == EhrConstraint::default(),
            Source::Rm(rm) => {
                rm.constraint == NodeConstraint::default() && scope_states_no_value(&rm.scope)
            }
            Source::Version(version) => scope_states_no_value(&version.scope),
        });
    if !bare {
        return false;
    }
    let mut plain = true;
    ir.for_each_path(&mut |path| {
        plain &= match path {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => has_no_predicate(leaf),
            PathTarget::Version { .. } | PathTarget::Ehr { .. } => true,
        };
    });
    plain
}

/// Whether `scope` compares no version attribute with a value.
fn scope_states_no_value(scope: &VersionScope) -> bool {
    matches!(scope, VersionScope::Latest | VersionScope::All)
}

/// Whether no step of `leaf` carries a predicate.
fn has_no_predicate(leaf: &LeafPath) -> bool {
    leaf.root_predicate.is_none()
        && leaf.anchor.iter().all(|step| step.predicate.is_none())
        && leaf.fragment.iter().all(|step| step.predicate.is_none())
}

/// The text and the bound values of `statement`, whose page limit is written
/// into the text when it is `stated`.
pub(super) fn render(
    statement: &impl QueryStatementWriter,
    stated: Option<u64>,
) -> (String, SqlxValues) {
    let mut text = Text {
        sql: String::with_capacity(256),
        values: Vec::new(),
        stated,
    };
    statement.build_collect_into(PostgresQueryBuilder, &mut text);
    (text.sql, SqlxValues(Values(text.values)))
}

/// A statement being rendered: every value bound as `$n`, but for the row
/// counts [`Text::written`] names.
struct Text {
    sql: String,
    values: Vec<Value>,
    stated: Option<u64>,
}

impl Text {
    /// The count to write for `value`: the stated limit after a `LIMIT`, and
    /// the zero of a fence after an `OFFSET`, which a page never binds.
    fn written(&self, value: &Value) -> Option<u64> {
        let Value::BigUnsigned(Some(count)) = value else {
            return None;
        };
        let written = (self.stated == Some(*count) && self.sql.ends_with(" LIMIT "))
            || (*count == 0 && self.sql.ends_with(" OFFSET "));
        written.then_some(*count)
    }
}

impl fmt::Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.sql.write_str(text)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sql)
    }
}

impl SqlWriter for Text {
    fn push_param<T: QueryBuilder>(&mut self, value: Value, _: &T) {
        // NOTE: `fmt::Write` for `String` never fails.
        let _ = if let Some(count) = self.written(&value) {
            write!(self.sql, "{count}")
        } else {
            self.values.push(value);
            write!(self.sql, "${}", self.values.len())
        };
    }

    fn as_writer(&mut self) -> &mut dyn fmt::Write {
        self
    }
}
