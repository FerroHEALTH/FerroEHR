// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The structure steps a sorted page binds after its sort (#7543).
//!
//! A streaming statement with `ORDER BY` and a `LIMIT` sorts every row it
//! reads, and binds every structure step its SELECT paths descend through for
//! each of them, though it returns only the page. A step under a single-valued
//! RM attribute binds at most one node row, so as a left binding it neither
//! removes a row nor adds one; when no condition and no sort key reads it, it
//! is bound after the page, over the page's rows alone:
//!
//! `SELECT "dq".*, <its cells> FROM (<the statement>) AS "dq" JOIN LATERAL
//! (<its parent's key, again>) … LEFT JOIN LATERAL (<the step>) … ORDER BY
//! <the hidden sort keys>`.
//!
//! No openEHR spec governs the join mechanics: our own design.

use std::collections::BTreeSet;

use sea_query::{Asterisk, Expr, ExprTrait as _, JoinType, Order, Query, SelectStatement};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{Coercion, LeafPath, PathTarget, SelectValue, StructureStep};
use crate::db::iden::Node;

use super::expr::{col, derived_col, iden, type_cond};
use super::from::attribute_child;
use super::late::{self, Joint, Late};
use super::{Builder, ValueMode};

/// The alias of the statement under the page's bindings.
const PAGE: &str = "dq";

/// The parent key columns a step binding reads, by the suffix of the hidden
/// column that carries each through the page.
pub(super) const PARENT_KEY: [(Node, &str); 4] = [
    (Node::VoId, "vo"),
    (Node::SysVersion, "sv"),
    (Node::Num, "num"),
    (Node::NumCap, "cap"),
];

/// The bindings of a statement bound after its page.
#[derive(Debug, Default)]
pub(super) struct Deferred {
    /// The step prefixes, by source, that may bind after the page.
    allowed: Vec<(usize, Vec<StructureStep>)>,
    /// Each binding bound after the page: its alias and its rows.
    bindings: Vec<(String, SelectStatement)>,
    /// The aliases of those bindings.
    aliases: BTreeSet<String>,
    /// The aliases in the page a binding descends from.
    parents: Vec<String>,
    /// The cells read off the bindings: each expression and its alias.
    cells: Vec<(Expr, String)>,
    /// The version and root rows bound after the page, with every cell
    /// ([`super::late`]).
    late: Option<Late>,
    /// The step under the late root whose row the root's own read holds.
    joint: Option<Joint>,
}

impl Deferred {
    /// Whether the binding of `prefix` under `source` is bound after the page.
    pub(super) fn allows(&self, source: usize, prefix: &[StructureStep]) -> bool {
        self.allowed
            .iter()
            .any(|(held, steps)| *held == source && steps.as_slice() == prefix)
    }

    /// Whether `alias` is bound after the page.
    pub(super) fn binds(&self, alias: &str) -> bool {
        self.aliases.contains(alias)
    }

    /// The aliases of the cells selected after the page, in the order the
    /// wrapped statement selects them.
    pub(super) fn cell_aliases(&self) -> impl Iterator<Item = &str> {
        self.cells.iter().map(|(_, alias)| alias.as_str())
    }

    /// Selects `expr` as `alias` after the page.
    pub(super) fn cell(&mut self, expr: Expr, alias: &str) {
        self.cells.push((expr, alias.to_owned()));
    }

    /// Records that `alias` binds after the page under `parent`.
    fn bind(&mut self, parent: &str, alias: &str) {
        if !self.binds(parent) && !self.parents.iter().any(|p| p == parent) {
            self.parents.push(parent.to_owned());
        }
        self.aliases.insert(alias.to_owned());
    }

    /// `page`, the statement whose sort keys are the hidden columns `keys`,
    /// under the bindings bound after it, sorted again by those keys; the
    /// parents' keys are selected into `page` first. Under [`Late`] the
    /// page's cells move after it, beside the version and root rows.
    ///
    /// # Errors
    /// [`SqlError`] from [`late::split`].
    pub(super) fn wrap(
        mut self,
        mut page: SelectStatement,
        keys: &[(String, bool)],
    ) -> Result<SelectStatement, SqlError> {
        if let Some(late) = &self.late {
            let moved = late::split(&mut page)?;
            self.cells.splice(0..0, moved);
            if !self.parents.iter().any(|parent| parent == late.root()) {
                self.parents.insert(0, late.root().to_owned());
            }
            late.carry(&mut page);
        }
        for (k, parent) in self.parents.iter().enumerate() {
            for (column, suffix) in PARENT_KEY {
                page.expr_as(col(parent, column), iden(&format!("dp{k}_{suffix}")));
            }
        }
        let mut outer = Query::select();
        outer.column((iden(PAGE), Asterisk));
        for (expr, alias) in self.cells {
            outer.expr_as(expr, iden(&alias));
        }
        outer.from_subquery(page, iden(PAGE));
        if let Some(late) = &self.late {
            late.bind_version(&mut outer, PAGE);
        }
        for (k, parent) in self.parents.iter().enumerate() {
            if let Some(late) = self.late.as_ref().filter(|late| late.root() == parent) {
                late.bind_root(&mut outer, PAGE, &format!("dp{k}"), self.joint.take());
                continue;
            }
            let mut key = Query::select();
            for (column, suffix) in PARENT_KEY {
                key.expr_as(derived_col(PAGE, &format!("dp{k}_{suffix}")), column);
            }
            outer.join_lateral(JoinType::Join, key, iden(parent.as_str()), Expr::val(true));
        }
        for (alias, rows) in self.bindings {
            outer.join_lateral(
                JoinType::LeftJoin,
                rows,
                iden(alias.as_str()),
                Expr::val(true),
            );
        }
        for (key, ascending) in keys {
            let order = if *ascending { Order::Asc } else { Order::Desc };
            outer.order_by_expr(derived_col(PAGE, key), order);
        }
        Ok(outer)
    }
}

/// The node rows of a left binding: `table` as `inner`, under `on`, behind an
/// `OFFSET 0` fence that keeps the binding a `LATERAL` the planner probes.
pub(super) fn bound_rows(
    table: impl sea_query::IntoIden,
    inner: &str,
    on: Expr,
) -> SelectStatement {
    let mut rows = Query::select();
    rows.column((iden(inner), Asterisk))
        .from_as(table, iden(inner))
        .and_where(on)
        .offset(0);
    rows
}

impl Builder<'_> {
    /// Plans which SELECT step bindings bind after the page, or none.
    ///
    /// Only a streaming statement with a sort and a `LIMIT`, no `DISTINCT` and
    /// no aggregate binds after its page. A prefix binds after it when every
    /// leaf through it is a data leaf a SELECT column is, neither a whole object nor
    /// guarded by a root predicate, whose steps are all single-valued and which
    /// crosses no list, whose elements are rows of the page; a WHERE
    /// leaf, or a sort key that does not read a promoted column, keeps every
    /// prefix it descends through in the page.
    pub(super) fn plan_deferral(&mut self) {
        let ir = self.ir;
        if !self.streaming
            || self.ctx.limit.is_none()
            || ir.order_by.is_empty()
            || ir.distinct
            || ir.aggregates()
        {
            return;
        }
        let mut wanted: Vec<(usize, Vec<StructureStep>)> = Vec::new();
        let mut kept: Vec<(usize, Vec<StructureStep>)> = Vec::new();
        let prefixes = |leaf: &LeafPath| {
            (1..=leaf.anchor.len())
                .filter_map(|n| {
                    leaf.anchor
                        .get(..n)
                        .map(|steps| (leaf.source.0, steps.to_vec()))
                })
                .collect::<Vec<_>>()
        };
        for column in &ir.select {
            // A function is a cell of the page, so what it reads binds in the page.
            let after = matches!(column.value, SelectValue::Path(_));
            column.value.for_each_path(&mut |target| match target {
                PathTarget::Data(leaf)
                    if after
                        && !leaf.is_whole_object()
                        && leaf.root_predicate.is_none()
                        && !leaf.fragment_multi_valued()
                        && leaf.anchor.iter().all(|s| !s.multi_valued) =>
                {
                    wanted.extend(prefixes(leaf));
                }
                PathTarget::Data(leaf) | PathTarget::EhrStatus(leaf) => kept.extend(prefixes(leaf)),
                _ => {}
            });
        }
        if let Some(filter) = &ir.filter {
            filter.for_each_path(&mut |target| {
                if let PathTarget::Data(leaf) | PathTarget::EhrStatus(leaf) = target {
                    kept.extend(prefixes(leaf));
                }
            });
        }
        for key in &ir.order_by {
            if let PathTarget::Data(leaf) | PathTarget::EhrStatus(leaf) = &key.path {
                let coercion = key.path.coercion();
                let promoted = matches!(key.path, PathTarget::Data(_))
                    && coercion != Coercion::Raw
                    && self
                        .promoted_leaf_expr(leaf, ValueMode::Value(coercion))
                        .is_some();
                if !promoted {
                    kept.extend(prefixes(leaf));
                }
            }
        }
        wanted.retain(|prefix| !kept.contains(prefix));
        if !wanted.is_empty() || self.named.late.is_some() {
            self.deferred = Some(Deferred {
                allowed: wanted,
                late: self.named.late.clone(),
                ..Deferred::default()
            });
        }
    }

    /// Binds `step` under `parent` after the page, as [`Builder::left_bind`]
    /// binds it in the page, and returns its alias.
    ///
    /// # Errors
    /// [`AqlError`] from the step's type and predicate conditions.
    pub(super) fn defer_step(
        &mut self,
        parent: &str,
        step: &StructureStep,
    ) -> Result<String, AqlError> {
        let alias = format!("b{}", self.next_ctr());
        let inner = format!("{alias}_n");
        let joint = self.deferred.as_ref().and_then(|deferred| {
            let late = deferred.late.as_ref()?;
            (late.root() == parent && deferred.joint.is_none()).then(|| late.clone())
        });
        let Some(late) = joint else {
            let mut rows = bound_rows(Node::Table, &inner, self.step_on(&inner, parent, step)?);
            // NOTE: our own design (#7707), a deferred step is single-valued, so its scan of the
            // parent's subtree stops at the one row it binds.
            rows.limit(1);
            if let Some(deferred) = self.deferred.as_mut() {
                deferred.bind(parent, &alias);
                deferred.bindings.push((alias.clone(), rows));
            }
            return Ok(alias);
        };
        let joint = Joint {
            alias: alias.clone(),
            scan: self.step_on(&late.scanned(), &late.keys(), step)?,
            elem: self.step_on(&inner, &late.keys(), step)?,
        };
        if let Some(deferred) = self.deferred.as_mut() {
            deferred.bind(parent, &alias);
            deferred.joint = Some(joint);
        }
        Ok(alias)
    }

    /// The condition that the node row `inner` is the row `step` binds under
    /// `parent`, as [`Builder::left_bind`] binds it in the page.
    ///
    /// # Errors
    /// [`AqlError`] from the step's type and predicate conditions.
    fn step_on(
        &mut self,
        inner: &str,
        parent: &str,
        step: &StructureStep,
    ) -> Result<Expr, AqlError> {
        let mut on = super::expr::hot(inner, Node::Tier).and(attribute_child(
            inner,
            parent,
            &step.attribute,
        ));
        if let Some(cond) = type_cond(inner, &step.node_types)? {
            on = on.and(cond);
        }
        if let Some(predicate) = &step.predicate {
            for cond in self.node_constraint_conds(inner, predicate)? {
                on = on.and(cond);
            }
        }
        Ok(on)
    }
}
