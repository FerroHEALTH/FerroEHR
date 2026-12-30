// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry a range on a value gives a statement (`super::anchor`), and the
//! look that decides it beside an archetype.
//!
//! A range index keys a row by its own `archetype_node_id`, and an at-code is
//! shared by every archetype, so beside a source that names an archetype a
//! range may keep far more rows than the archetype has (#7554). The planner
//! cannot tell: its statistics hold the share of the at-code and the share of
//! the values apart. So [`super::build`] enters by the archetype, and the
//! executor first runs a [`Look`]: whether the range holds at most a quarter as
//! many rows as the archetype. Only then does the statement enter by the range
//! ([`build_entered`], #8473). A look first asks the planner how many rows it expects of
//! each. That of the archetype it knows well, and a range it expects past the quarter
//! already is not read; any other is read up to its bound, since the planner takes the
//! node id and the class of a row for independent and expects too few. Statistics older
//! than the store may expect far more of the archetype than it has, so a range that
//! holds few rows is held against the index entries of the archetype last. A look counts
//! what the entry visits, the rows of the at-code in the range, and none is taken for a
//! step that names no at-code, whose rows no range index holds together. No openEHR spec
//! governs access paths: our own design.

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait, Order, PostgresQueryBuilder, Query, SelectStatement, UnionType};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};
use serde::Deserialize;

use crate::aql::error::AqlError;
use crate::aql::exec::READ_MARK;
use crate::aql::ir::{self, LeafPath, Params, PathTarget, QueryDomain, QueryIr};
use crate::db::iden::Node;

use super::anchor::{Ranged, TextLeaf, ValueAnchor, leaf_step, text_test};
use super::anchorable::{Anchorable, Bound};
use super::entry::ehr_type_indexed;
use super::expr::{binoper, col, hot, iden, type_cond};
use super::head::is_root_only;
use super::{Builder, PreparedQuery, SqlCtx, stored_time, streamed};

/// How many rows of the archetype outweigh one row of the range.
///
/// A statement entered by the range reads up to three times the pages for each row
/// it keeps that one entered by the archetype reads for each of its rows: 46 against
/// 15 for an ordered page and 32 against 14 for a count, over 600,000 compositions
/// (#8473). The look adds one page of the range and the index entries of the
/// archetype. Four is the first whole number above that sum.
const OUTWEIGHS: u64 = 4;

/// The most rows of the archetype a look goes by, [`OUTWEIGHS`] times the most rows
/// of the range it reads.
///
/// It bounds the look where the statement reads less than the whole archetype,
/// as an access condition may make it. No openEHR spec governs it: our own
/// tuning.
const LOOKED_AT: u64 = 400_000;

/// Which ranges beside an archetype a statement is built with an entry for.
#[derive(Debug, Clone, Default)]
pub(super) enum Beside {
    /// None: the archetype is the entry.
    #[default]
    Archetype,
    /// Every one, to find those a look is taken for.
    Every,
    /// The one on this leaf, which a look found few rows for.
    Few(Box<LeafPath>),
}

/// The question whether the range on `leaf` holds few rows beside those of the
/// archetype its source names.
pub struct Look {
    /// The leaf the range compares.
    pub leaf: LeafPath,
    /// The rows of the archetype.
    held: SelectStatement,
    /// The rows of the at-code in the range, which an entry by it visits.
    kept: SelectStatement,
}

/// The answer of [`Look::estimate`], as `EXPLAIN (FORMAT JSON)` writes it: one plan
/// that appends the rows of the range to those of the archetype.
#[derive(Debug, Deserialize)]
pub struct Estimate(Vec<Explained>);

/// One explained statement.
#[derive(Debug, Deserialize)]
struct Explained {
    /// Its outermost plan node.
    #[serde(rename = "Plan")]
    plan: Appended,
}

/// The plan node that appends the two sides, in their order.
#[derive(Debug, Deserialize)]
struct Appended {
    #[serde(rename = "Plans", default)]
    sides: Vec<Planned>,
}

/// The plan node of one side.
#[derive(Debug, Deserialize)]
struct Planned {
    /// The rows the planner expects of it.
    #[serde(rename = "Plan Rows")]
    rows: u64,
}

impl Estimate {
    /// The rows the planner expects of the archetype and of the range, or `None`
    /// for a plan of another shape, as one is that drops a side it knows empty.
    fn rows(&self) -> Option<(u64, u64)> {
        match self.0.as_slice() {
            [
                Explained {
                    plan: Appended { sides },
                },
            ] => match sides.as_slice() {
                [held, kept] => Some((held.rows, kept.rows)),
                _ => None,
            },
            _ => None,
        }
    }
}

// The leaf and the statements hold what the query compares with, so none prints.
impl std::fmt::Debug for Look {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Look").finish_non_exhaustive()
    }
}

impl Look {
    /// The statement whose answer, a JSON plan, holds how many rows the planner
    /// expects of the archetype and of the range ([`Estimate`]).
    ///
    /// The planner reads those off its statistics, `st_node_hot_archetype` among
    /// them, where a count of the archetype would read the index entries of every
    /// EHR. A `LIMIT` keeps each side out of a parallel plan, which states the rows
    /// of one worker.
    #[must_use]
    pub fn estimate(&self) -> (String, SqlxValues) {
        let side = |rows: &SelectStatement| {
            let mut rows = rows.clone();
            rows.limit(LOOKED_AT);
            let mut side = Query::select();
            side.expr(Expr::cust("1")).from_subquery(rows, iden("side"));
            side
        };
        let mut both = side(&self.held);
        both.union(UnionType::All, side(&self.kept));
        let (sql, values) = both.build_sqlx(PostgresQueryBuilder);
        (format!("{READ_MARK}EXPLAIN (FORMAT JSON) {sql}"), values)
    }

    /// The statement that counts the rows of the range, or answers `NULL` past a
    /// quarter of the rows `expected` of the archetype (`OUTWEIGHS`). `None` where
    /// the planner expects more of the range already, or no plan was given.
    ///
    /// It keeps one row past the quarter at most.
    #[must_use]
    pub fn few(&self, expected: &Estimate) -> Option<(String, SqlxValues)> {
        let (held, kept) = expected.rows()?;
        let most = held.div_euclid(OUTWEIGHS);
        if most == 0 || kept > most {
            return None;
        }
        let mut kept = self.kept.clone();
        kept.limit(most.saturating_add(1));
        let mut look = Query::select();
        look.expr(Expr::cust(format!(
            "CASE WHEN count(*) <= {most} THEN count(*) END"
        )))
        .from_subquery(kept, iden("few"));
        let (sql, values) = look.build_sqlx(PostgresQueryBuilder);
        Some((format!("{READ_MARK}{sql}"), values))
    }

    /// The statement that answers, in one Boolean, whether the archetype has the
    /// rows that outweigh `kept` rows of the range, or `None` for an empty range,
    /// which any archetype outweighs.
    ///
    /// It reads the index entries of the archetype until it has seen enough, so a
    /// frequent archetype ends it early, and a rare one costs it at most the entries
    /// the statement itself would enter by. The order is that of the index: without
    /// it, statistics that expect the archetype everywhere choose a walk of the table.
    #[must_use]
    pub fn outweighed(&self, kept: u64) -> Option<(String, SqlxValues)> {
        if kept == 0 {
            return None;
        }
        let enough = kept.saturating_mul(OUTWEIGHS);
        let mut held = self.held.clone();
        held.order_by((iden("a"), Node::EhrId), Order::Asc)
            .limit(enough);
        let mut look = Query::select();
        look.expr(Expr::cust(format!("count(*) >= {enough}")))
            .from_subquery(held, iden("held"));
        let (sql, values) = look.build_sqlx(PostgresQueryBuilder);
        Some((format!("{READ_MARK}{sql}"), values))
    }
}

/// The looks to take before `ir` is lowered, in the order of its conditions.
///
/// There is one for each range beside an archetype, when the statement reads
/// every match whatever its LIMIT and nothing else could be its entry.
///
/// # Errors
/// As [`super::build`].
pub fn looks(ir: &QueryIr, params: &Params, ctx: &SqlCtx) -> Result<Vec<Look>, AqlError> {
    if ir.filter.is_none() || (ir.order_by.is_empty() && !ir.aggregates()) {
        return Ok(Vec::new());
    }
    let ir = stored_time::exact(ir, params);
    let ir = ir.as_ref();
    let Some(filter) = ir.filter.as_ref() else {
        return Ok(Vec::new());
    };
    if streamed::statement_plan(ir, ctx).is_some() {
        return Ok(Vec::new());
    }
    let mut builder = Builder::new(ir, params, ctx);
    builder.beside = Beside::Every;
    let mut ranges = Vec::new();
    for conjunct in builder.anchorable(filter) {
        match conjunct {
            Anchorable::Range {
                leaf,
                ranged,
                bounds,
                units,
            } if builder.archetype_leads(leaf) && builder.reads_every_match(filter, leaf) => {
                ranges.push(builder.range(leaf, ranged, bounds, units)?);
            }
            // An entry the statement has without a look.
            _ => return Ok(Vec::new()),
        }
    }
    let looks = ranges
        .iter()
        .map(|range| builder.look(range))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(looks.into_iter().flatten().collect())
}

/// [`super::build`], entered by the range on `leaf` in place of the archetype
/// beside it, which a [`Look`] found few rows for.
///
/// The range only narrows the versions the statement visits and the condition
/// itself stays in it, so the answer is that of [`super::build`] whatever the
/// store has become since the look.
///
/// # Errors
/// As [`super::build`].
pub fn build_entered(
    ir: &QueryIr,
    params: &Params,
    ctx: &SqlCtx,
    leaf: LeafPath,
) -> Result<PreparedQuery, AqlError> {
    let ir = stored_time::exact(ir, params);
    let mut builder = Builder::new(&ir, params, ctx);
    builder.beside = Beside::Few(Box::new(leaf));
    Builder::lower(builder)
}

/// The range comparisons of one leaf: what they read and what each keeps.
pub(super) struct Range<'a> {
    pub(super) leaf: &'a LeafPath,
    ranged: Ranged,
    bounds: Vec<Kept>,
    units: Vec<Vec<&'a str>>,
}

/// The values one comparison keeps, lowered.
enum Kept {
    /// Those the operator relates to the bound.
    Compared(CompOp, Expr),
    /// Those of a list.
    OneOf(Vec<Expr>),
}

impl Range<'_> {
    /// The two conditions on a row `node` the comparisons keep: its RM type
    /// and the test of its value.
    fn conds(&self, node: &str) -> (Expr, Expr) {
        let tests = self
            .bounds
            .iter()
            .map(|bound| match bound {
                Kept::Compared(op, bound) => {
                    self.ranged.read(node).binary(binoper(*op), bound.clone())
                }
                Kept::OneOf(members) => self.ranged.read(node).is_in(members.iter().cloned()),
            })
            .reduce(ExprTrait::and)
            .unwrap_or_else(|| Expr::val(true));
        let of_type = Expr::cust_with_exprs(
            format!("$1 IN ({})", self.ranged.literals()),
            [col(node, Node::RmType)],
        );
        (of_type, tests)
    }

    /// [`Self::conds`] with the test of the units beside it, which the same row
    /// holds, so the planner enters by whichever of the two keeps fewer rows.
    fn conds_in_units(&self, node: &str) -> (Expr, Expr) {
        let (of_type, tests) = self.conds(node);
        let tests = self.units.iter().fold(tests, |tests, units| {
            tests.and(text_test(node, TextLeaf::Search, units))
        });
        (of_type, tests)
    }
}

/// Whether `target` is a path of the source `leaf` reads.
fn of_source(target: &PathTarget, leaf: &LeafPath) -> bool {
    matches!(target, PathTarget::Data(other) if other.source == leaf.source)
}

/// Whether `constraint` names an archetype and not the code of a node inside one.
pub(super) const fn names_archetype(constraint: Option<&ir::ArchetypeConstraint>) -> bool {
    matches!(
        constraint,
        Some(ir::ArchetypeConstraint::Archetype(_) | ir::ArchetypeConstraint::Param(_))
    )
}

impl Builder<'_> {
    /// The range `bounds` state on `leaf` in `units`, each bound lowered.
    ///
    /// # Errors
    /// [`AqlError`] from a bound the comparison itself refuses.
    pub(super) fn range<'q>(
        &mut self,
        leaf: &'q LeafPath,
        ranged: Ranged,
        bounds: Vec<Bound<'_>>,
        units: Vec<Vec<&'q str>>,
    ) -> Result<Range<'q>, AqlError> {
        let bounds = bounds
            .into_iter()
            .map(|bound| {
                Ok(match bound {
                    Bound::Compared(op, bound) => {
                        Kept::Compared(op, self.operand_value(bound, ranged.coercion())?)
                    }
                    Bound::OneOf(values) => {
                        Kept::OneOf(self.matches_members(values, ranged.coercion())?.1)
                    }
                })
            })
            .collect::<Result<Vec<_>, AqlError>>()?;
        Ok(Range {
            leaf,
            ranged,
            bounds,
            units,
        })
    }

    /// The anchor of the range comparisons of one leaf, or `None` when the
    /// leaf's step can bind a row that does not carry the value.
    ///
    /// # Errors
    /// [`AqlError`] from the leaf step's predicate lowering.
    pub(super) fn range_anchor(
        &mut self,
        range: &Range<'_>,
        first: bool,
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some((types, predicate)) = leaf_step(self.ir, range.leaf) else {
            return Ok(None);
        };
        if !range.ranged.binds(types) {
            return Ok(None);
        }
        let first = first || !self.streaming;
        self.row_anchor(range.leaf, predicate, (first, true), |_, node| {
            Ok(range.conds_in_units(node))
        })
    }

    /// The look for `range`, or `None` when its source is no RM class or its step
    /// names no at-code.
    ///
    /// A range index leads with the node id. Without one the entry visits the values
    /// of every node, and a name or another predicate beside it drops rows only after
    /// they were visited, so the look counts by the at-code and the range alone.
    ///
    /// # Errors
    /// [`AqlError`] from the type, archetype and step predicate lowerings.
    fn look(&self, range: &Range<'_>) -> Result<Option<Look>, AqlError> {
        let Some(ir::Source::Rm(source)) = self.ir.sources.get(range.leaf.source.0) else {
            return Ok(None);
        };
        let Some(code @ ir::ArchetypeConstraint::NodeCode(_)) = leaf_step(self.ir, range.leaf)
            .and_then(|(_, predicate)| predicate)
            .and_then(|predicate| predicate.archetype.as_ref())
        else {
            return Ok(None);
        };
        let mut held = Query::select();
        held.expr(Expr::cust("1"))
            .from_as(Node::Table, iden("a"))
            .and_where(hot("a", Node::Tier));
        if let Some(of_type) = type_cond("a", &source.rm_type)? {
            held.and_where(of_type);
        }
        if let Some(archetype) = &source.constraint.archetype {
            held.and_where(self.archetype_cond("a", archetype)?);
        }
        let mut kept = self.anchor_rows("r", None, &|_, node| Ok(range.conds(node)), false)?;
        kept.and_where(self.archetype_cond("r", code)?);
        kept.expr(Expr::cust("1"));
        Ok(Some(Look {
            leaf: range.leaf.clone(),
            held,
            kept,
        }))
    }

    /// Whether a statement reads every match of a range on `leaf` whatever its
    /// LIMIT, and nothing else in it could be its entry.
    ///
    /// An aggregate reads every match, and so do a sorted `DISTINCT` and an
    /// ORDER BY on a path of the contained source, which no index orders. Any
    /// other statement may stop at its LIMIT. One that names EHRs or a
    /// caseload, a version or an EHR predicate, or has a condition on another
    /// source, may enter there and read less.
    fn reads_every_match(&self, filter: &ir::Expr, leaf: &LeafPath) -> bool {
        let ends_late = self.ir.aggregates()
            || self
                .ir
                .order_by
                .first()
                .is_some_and(|key| self.ir.distinct || of_source(&key.path, leaf));
        ends_late
            && self.stands_alone(filter, leaf)
            && self.ir.domain == QueryDomain::Clinical
            && matches!(
                self.ir.sources.get(leaf.source.0),
                Some(ir::Source::Rm(source))
                    if ehr_type_indexed(&source.rm_type) && !is_root_only(&source.rm_type)
            )
    }

    /// Whether no EHR, no caseload, no version and no condition on another source
    /// than that of `leaf` narrows the statement.
    pub(super) fn stands_alone(&self, filter: &ir::Expr, leaf: &LeafPath) -> bool {
        let mut alone = true;
        filter.for_each_path(&mut |target| alone &= of_source(target, leaf));
        alone
            && self.ctx.ehr_ids.is_empty()
            && self.ctx.caseload.is_none()
            && self.ir.sources.iter().all(|source| match source {
                ir::Source::Ehr(ehr) => ehr.constraint == ir::EhrConstraint::default(),
                ir::Source::Rm(rm) => matches!(rm.scope, ir::VersionScope::Latest),
                ir::Source::Version(_) => false,
            })
    }

    /// Whether the archetype of `leaf`'s source, rather than a range on the
    /// leaf, is the statement's entry unless a [`Look`] says otherwise: the
    /// source names an archetype and the node the range reads does not. The
    /// range indexes key a row by its own `archetype_node_id`, and an at-code
    /// such as `at0004` is shared by every archetype, so it keeps the rows of
    /// all of them (#7554). No openEHR spec governs access paths: our own design.
    pub(super) fn archetype_leads(&self, leaf: &LeafPath) -> bool {
        let source = match self.ir.sources.get(leaf.source.0) {
            Some(ir::Source::Rm(source)) => source.constraint.archetype.as_ref(),
            _ => None,
        };
        // The node the range reads is the last structure step, or the source itself.
        let step = match leaf.anchor.last() {
            Some(step) => step.predicate.as_ref().and_then(|p| p.archetype.as_ref()),
            None => source,
        };
        names_archetype(source) && !names_archetype(step)
    }

    /// Whether a range on `leaf` beside an archetype is an entry of the
    /// statement being built.
    pub(super) fn enters_beside(&self, leaf: &LeafPath) -> bool {
        match &self.beside {
            Beside::Archetype => false,
            Beside::Every => true,
            Beside::Few(few) => few.as_ref() == leaf,
        }
    }
}
