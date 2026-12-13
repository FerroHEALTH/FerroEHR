// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! SELECT-clause lowering (QUERY master03 §SELECT, §DISTINCT, §Aggregate
//! functions): identified paths, literals, aggregates, and scalar functions;
//! whole-object columns project four locator columns the executor reassembles
//! through the node codec.
//!
//! No openEHR spec governs the projection mechanics — this is our own design.
//! Every structure step a SELECT path descends through is bound once per row
//! ([`Builder::bind_select_paths`] states the row grain). A cell is rendered in
//! Rust from the values its columns return (`project`); a `SELECT DISTINCT`
//! and an attestation list emit `to_jsonb(expr)`, and a whole structure object
//! emits (`vo_id`, `sys_version`, `num`, `num_cap`) and is reassembled at read
//! time.

use sea_query::{
    Alias, Expr, ExprTrait as _, Func, PostgresQueryBuilder, QueryBuilder as _, SqlWriterValues,
    WindowStatement,
};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{
    AggFunc, Coercion, LeafPath, PathTarget, QueryIr, SelectColumn, SelectValue, StructureStep,
};
use crate::db::iden::{Node, VersionRow};

use super::expr::{col, leaf_path_string, literal_value, order_coercion, to_jsonb, type_cond};
use super::from::BoundEdge;
use super::{Builder, CellKind, ColumnSpec, ValueMode};

impl Builder<'_> {
    pub(super) fn build_select(&mut self) -> Result<Vec<ColumnSpec>, AqlError> {
        let mut specs = Vec::with_capacity(self.ir.select.len());
        for (i, col) in self.ir.select.clone().iter().enumerate() {
            specs.push(self.emit_select_column(i, col)?);
        }
        Ok(specs)
    }

    /// Append the hidden access-logging columns: the EHR id of each bound
    /// `EHR` source and each bound VO root, after the projection.
    ///
    /// Returns their SQL aliases, or empty when this plan cannot carry them:
    /// `SELECT DISTINCT`, where an extra column changes which rows are
    /// distinct. An aggregate projection, where an ungrouped column is not
    /// valid SQL, carries per row the array of the distinct EHRs its
    /// aggregate read instead, so each EHR that contributed is named (#5639).
    /// The contract is on [`super::ACCESS_EHR_PREFIX`].
    ///
    /// Beside each, for a query a request judges, it appends whether that EHR
    /// carries `EHR_ACCESS` settings ([`super::ACCESS_SETTLED_PREFIX`]),
    /// returned second.
    pub(super) fn build_access_ehr_columns(&mut self, ir: &QueryIr) -> (Vec<String>, Vec<String>) {
        let aggregates = ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        let served = self.served_ehr_ids();
        if ir.distinct || served.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut aliases = Vec::with_capacity(served.len());
        let mut settled = Vec::with_capacity(served.len());
        for (i, ehr) in served.into_iter().enumerate() {
            let alias = format!("{}{i}", super::ACCESS_EHR_PREFIX);
            // NOTE: our own design (#5588), only a query a request judges records grounds,
            // so only its statement asks which served EHRs carry settings.
            if self.ctx.ehr_access.groups().is_some() {
                let flag = format!("{}{i}", super::ACCESS_SETTLED_PREFIX);
                let held = super::access::settled(&self.ctx.ehr_access, ehr.clone());
                let held = if aggregates {
                    contributing(ehr.clone(), Some(held))
                } else {
                    held
                };
                self.q.expr_as(held, Alias::new(flag.as_str()));
                settled.push(flag);
            }
            // NOTE: our own design (#5639), every EHR whose data an aggregate read is accessed
            // (EHDS Art. 9), so the aggregate names them as an array beside its own columns.
            let ehr = if aggregates {
                contributing(ehr, None)
            } else {
                ehr
            };
            self.q.expr_as(ehr, Alias::new(alias.as_str()));
            aliases.push(alias);
        }
        (aliases, settled)
    }

    /// Append the hidden version-locator columns: one `(vo_id, sys_version)`
    /// pair per bound VO root, under the same two exclusions as the access-EHR
    /// columns, so the origins of the served data aggregate over exactly the
    /// version rows that were served (#3212).
    pub(super) fn build_access_version_columns(&mut self, ir: &QueryIr) -> Vec<(String, String)> {
        let aggregates = ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        let roots = self.served_roots();
        if ir.distinct || aggregates || roots.is_empty() {
            return Vec::new();
        }
        let mut aliases = Vec::with_capacity(roots.len());
        for (i, (root, _)) in roots.iter().enumerate() {
            let vo = format!("{}{i}", super::ACCESS_VO_PREFIX);
            let sv = format!("{}{i}", super::ACCESS_SV_PREFIX);
            self.q
                .expr_as(col(root, Node::VoId), Alias::new(vo.as_str()));
            self.q
                .expr_as(col(root, Node::SysVersion), Alias::new(sv.as_str()));
            aliases.push((vo, sv));
        }
        aliases
    }

    /// Append the hidden policy and definition revisions, read from the
    /// view `request_revisions` at the statement's snapshot, so a request
    /// that confirms its policy copies after it ran checks them against the
    /// revisions in force beside the rows it was served (#6320). In a ride
    /// (`ride`), the party store's revisions beside them, through
    /// `party_door.party_revisions(held)`. Only the first row served carries them
    /// ([`Self::first_served_row`]); every row carries them where it cannot.
    pub(super) fn build_revision_columns(&mut self, ride: bool, order: &WindowStatement) {
        let first = self.first_served_row(order);
        let mut column = |read: Expr, alias: &str| {
            let cell = match &first {
                Some(first) => Expr::case(first.clone(), read).into(),
                None => read,
            };
            self.q.expr_as(cell, Alias::new(alias));
        };
        column(
            Expr::cust("(SELECT rr.policy FROM request_revisions rr)"),
            super::POLICY_REVISION_COL,
        );
        column(
            Expr::cust("(SELECT rr.definitions FROM request_revisions rr)"),
            super::DEFINITION_REVISION_COL,
        );
        if ride {
            column(
                Expr::cust_with_values(
                    "(SELECT ROW(pr.grants, pr.facts_behind, pr.bindings) \
                     FROM party_door.party_revisions($1::pg_snapshot) pr)",
                    [super::shape::held_snapshot()],
                ),
                super::PARTY_REVISIONS_COL,
            );
        }
    }

    /// The condition that holds on the first row the statement serves: its
    /// `row_number()` over the statement's own `order`, which PostgreSQL
    /// numbers before `OFFSET` skips. `None` for a `DISTINCT`, where a column
    /// that varies by row changes which rows are distinct, for an aggregate,
    /// for an ordered statement with a `LIMIT`, whose bounded sort a window
    /// above it would make whole, and for an order that binds a value, which
    /// the window would bind apart and so sort once more.
    fn first_served_row(&self, order: &WindowStatement) -> Option<Expr> {
        let aggregates = self
            .ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        let bounded_sort =
            !self.ir.order_by.is_empty() && self.ctx.limit.is_some_and(|limit| limit >= 0);
        if self.ir.distinct || aggregates || bounded_sort {
            return None;
        }
        let mut window = SqlWriterValues::new("$", true);
        PostgresQueryBuilder.prepare_window_statement(order, &mut window);
        let (window, values) = window.into_parts();
        if !values.0.is_empty() {
            return None;
        }
        let first = match self.ctx.offset.filter(|offset| *offset > 0) {
            Some(offset) => Expr::cust_with_values(
                "$1 + 1",
                [sea_query::Value::from(u64::try_from(offset).unwrap_or(0))],
            ),
            None => Expr::cust("1"),
        };
        Some(Expr::cust(format!("row_number() OVER ({window})")).eq(first))
    }

    fn emit_select_column(&mut self, i: usize, col: &SelectColumn) -> Result<ColumnSpec, AqlError> {
        let name = col.alias.clone().unwrap_or_else(|| format!("#{i}"));
        match &col.value {
            SelectValue::Path(PathTarget::Data(leaf)) if leaf.is_whole_object() => {
                let mut spec = self.emit_whole_object(i, name, leaf)?;
                // Prefer the query's own path text (the CNF goldens compare it
                // verbatim; `"/"` for a bare variable).
                if col.path.is_some() {
                    spec.path.clone_from(&col.path);
                }
                return Ok(spec);
            }
            // `e/ehr_status` (whole) / `e/ehr_status/<structure child>` (whole):
            // join the EHR_STATUS root, then reassemble the addressed subtree.
            SelectValue::Path(PathTarget::EhrStatus(leaf)) if leaf.is_whole_object() => {
                self.ensure_ehr_status_root(leaf.source.0)?;
                let mut spec = self.emit_whole_object(i, name, leaf)?;
                if col.path.is_some() {
                    spec.path.clone_from(&col.path);
                }
                return Ok(spec);
            }
            _ => {}
        }
        if let Some(mut spec) = self.rendered_column(i, col)? {
            // NOTE: our own design (#6004), a debug build selects the jsonb cell beside the
            // rendered one, so every AQL test holds the two to the same bytes (`aql::read`).
            if self.references {
                let reference = format!("ref{i}");
                self.emit_sql_cell(col, &reference)?;
                spec.reference = Some(reference);
            }
            return Ok(spec);
        }
        let sql_col = format!("col{i}");
        self.emit_sql_cell(col, &sql_col)?;
        Ok(ColumnSpec {
            name,
            path: match &col.value {
                SelectValue::Path(target) => {
                    col.path.clone().or_else(|| target_path_string(target))
                }
                _ => None,
            },
            kind: CellKind::Scalar,
            sql_cols: vec![sql_col],
            reference: None,
        })
    }

    /// Selects SELECT column `col` as the jsonb cell PostgreSQL builds,
    /// under `alias`: the form of a `SELECT DISTINCT`, an attestation list
    /// and a debug build's reference cell.
    ///
    /// # Errors
    /// [`AqlError`] from lowering the column's value.
    fn emit_sql_cell(&mut self, col: &SelectColumn, alias: &str) -> Result<(), AqlError> {
        let expr = match &col.value {
            SelectValue::Path(target) => self.value_expr(target, ValueMode::Projection)?,
            SelectValue::Literal(lit) => Expr::val(literal_value(lit)),
            SelectValue::Aggregate {
                func,
                arg,
                distinct,
            } => self.aggregate_value(*func, arg.as_ref(), *distinct)?,
            SelectValue::Function { func, args } => self.scalar_fn_expr(*func, args)?,
        };
        let after_page = match &col.value {
            SelectValue::Path(PathTarget::Data(leaf)) => self
                .walk_start(leaf)
                .is_ok_and(|(start, _)| self.deferred.as_ref().is_some_and(|d| d.binds(&start))),
            _ => false,
        };
        match self.deferred.as_mut().filter(|_| after_page) {
            Some(deferred) => deferred.cell(to_jsonb(expr), alias),
            None => {
                self.q.expr_as(to_jsonb(expr), Alias::new(alias));
            }
        }
        Ok(())
    }

    fn emit_whole_object(
        &mut self,
        i: usize,
        name: String,
        leaf: &LeafPath,
    ) -> Result<ColumnSpec, AqlError> {
        let anchor = self.whole_object_alias(leaf)?;
        // A root predicate guards the projection: a row whose source node does
        // not satisfy it serves a NULL cell, never a dropped row — expressed by
        // CASE-guarding the vo_id locator alone (the executor short-circuits a
        // NULL vo_id to a null cell before reading the other three).
        let root_cond = match &leaf.root_predicate {
            Some(pred) => {
                let src = self.source_node(leaf.source.0)?;
                self.node_constraint_conds(&src, pred)?
                    .into_iter()
                    .reduce(sea_query::ExprTrait::and)
            }
            None => None,
        };
        let cols = ["vo", "sv", "num", "cap"];
        let node_cols = ["vo_id", "sys_version", "num", "num_cap"];
        let mut sql_cols = Vec::with_capacity(4);
        // The locator names the VERSION: a root anchor reads that version's
        // body, and a subtree anchor resolves the content key through its row
        // (`crate::storage::node_repo::read_subtrees_canonical`, #4415), so a
        // version sharing its predecessor's rows still serves its own uid.
        let version_alias = self
            .version_alias_of(leaf.source.0)
            .or_else(|| self.ehr_status_vo.get(&leaf.source.0).cloned());
        for (suffix, ncol) in cols.iter().zip(node_cols) {
            let sql_col = format!("col{i}_{suffix}");
            let locator = match (ncol, &version_alias) {
                ("sys_version", Some(voa)) => col(voa, VersionRow::SysVersion),
                _ => col(&anchor, ncol),
            };
            let expr: Expr = match (&root_cond, ncol) {
                (Some(cond), "vo_id") => sea_query::CaseStatement::new()
                    .case(cond.clone(), locator)
                    .into(),
                _ => locator,
            };
            self.q.expr_as(expr, Alias::new(sql_col.as_str()));
            sql_cols.push(sql_col);
        }
        Ok(ColumnSpec {
            name,
            path: Some(leaf_path_string(leaf)),
            kind: CellKind::WholeObject,
            sql_cols,
            reference: None,
        })
    }

    /// Resolves a whole-object leaf to the alias of the node it addresses:
    /// the source node for an empty anchor, else the node
    /// [`Self::bind_select_paths`] bound for the full anchor.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] when the anchor was not bound (a lowering
    /// defect: every SELECT path is bound before the columns are emitted).
    fn whole_object_alias(&self, leaf: &LeafPath) -> Result<String, AqlError> {
        let (start, rest) = self.walk_start(leaf)?;
        if !rest.is_empty() {
            return Err(SqlError::Unsupported(
                "a whole-object projection whose structure steps are unbound".to_owned(),
            )
            .into());
        }
        Ok(start)
    }

    /// Binds, once per row, every structure step the SELECT paths descend
    /// through (QUERY master03 §SELECT).
    ///
    /// Each step is bound as a FROM variable with [`Builder::left_bind`], and
    /// paths that share a step prefix share its binding, so two leaves under one
    /// `EVENT` read the same `EVENT`. A step matching several nodes yields a row
    /// per node (BASE `architecture_overview/master11-paths.adoc` §Archetype path
    /// Predicate); one matching none yields one row with `NULL` cells, so the
    /// projection removes no row. The row grain is our own design, since the
    /// specification leaves it open.
    ///
    /// # Errors
    /// [`AqlError`] from resolving a path's source node or a step predicate.
    pub(super) fn bind_select_paths(&mut self) -> Result<(), AqlError> {
        let mut leaves: Vec<(bool, LeafPath)> = Vec::new();
        let mut collect = |t: &PathTarget| leaves.extend(bindable_leaf(t));
        // Aggregate arguments add no binding: an aggregate reads every data
        // item of its own path per row (`aggregate_over_items`).
        for column in &self.ir.select {
            if !matches!(column.value, SelectValue::Aggregate { .. }) {
                column.value.for_each_path(&mut collect);
            }
        }
        for (ehr_status, leaf) in leaves {
            if ehr_status {
                self.ensure_ehr_status_root(leaf.source.0)?;
            }
            if leaf.anchor.is_empty() {
                continue;
            }
            let mut parent = self.source_node(leaf.source.0)?;
            let mut prefix: Vec<StructureStep> = Vec::with_capacity(leaf.anchor.len());
            for step in &leaf.anchor {
                prefix.push(step.clone());
                let existing = self
                    .step_bindings
                    .iter()
                    .find(|b| b.source == leaf.source.0 && b.steps == prefix)
                    .map(|b| b.alias.clone());
                if let Some(alias) = existing {
                    parent = alias;
                    continue;
                }
                let after_page = self
                    .deferred
                    .as_ref()
                    .is_some_and(|deferred| deferred.allows(leaf.source.0, &prefix));
                let alias = if after_page {
                    self.defer_step(&parent, step)?
                } else {
                    self.left_bind(
                        &parent,
                        BoundEdge::Attribute(&step.attribute),
                        |b, inner| {
                            let mut conds: Vec<Expr> =
                                type_cond(inner, &step.node_types)?.into_iter().collect();
                            if let Some(pred) = &step.predicate {
                                conds.extend(b.node_constraint_conds(inner, pred)?);
                            }
                            Ok(conds)
                        },
                    )?
                };
                self.step_bindings.push(super::StepBinding {
                    source: leaf.source.0,
                    steps: prefix.clone(),
                    alias: alias.clone(),
                });
                parent = alias;
            }
        }
        Ok(())
    }

    /// The deepest node bound for `leaf`'s anchor prefix, and the anchor steps
    /// left below it.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] when the leaf's source has no node alias.
    pub(super) fn walk_start<'l>(
        &self,
        leaf: &'l LeafPath,
    ) -> Result<(String, &'l [StructureStep]), AqlError> {
        let mut start = self.source_node(leaf.source.0)?;
        let mut rest = leaf.anchor.as_slice();
        let mut depth = 0;
        for binding in &self.step_bindings {
            if binding.source != leaf.source.0
                || binding.steps.len() <= depth
                || !leaf.anchor.starts_with(&binding.steps)
            {
                continue;
            }
            let Some(below) = leaf.anchor.get(binding.steps.len()..) else {
                continue;
            };
            depth = binding.steps.len();
            start.clone_from(&binding.alias);
            rest = below;
        }
        Ok((start, rest))
    }
}

/// Builds an aggregate over every data item a path selects, across all rows
/// (QUERY master03 §Aggregate functions).
///
/// `items` is the per-row walk ([`Builder::leaf_items`]) with the WHERE
/// clause of the steps it shares ([`Builder::where_filter_for`]), and `item`
/// one item's value. Each row aggregates its items in a correlated subquery
/// and the rows combine: `COUNT` and `SUM` sum, `MIN` and `MAX` take the
/// extreme, `AVG` divides summed sums by summed counts, and `COUNT(DISTINCT
/// …)` counts the distinct elements of the rows' jsonb arrays. The walk adds
/// no row. No openEHR spec governs the lowering: our own design.
fn aggregate_over_items(
    func: AggFunc,
    distinct: bool,
    items: &sea_query::SelectStatement,
    item: &Expr,
) -> Expr {
    let per_row = |agg: Expr| -> Expr {
        let mut sub = items.clone();
        sub.expr(agg);
        Expr::from(sub)
    };
    let count = || per_row(Expr::from(Func::count(item.clone())));
    let sum = || per_row(Expr::from(Func::sum(item.clone())));
    match func {
        AggFunc::Count if distinct => {
            // NOTE: QUERY master03 §COUNT does not define value equality for DISTINCT;
            // ours is jsonb equality (numbers by value, so 120 and 120.0 are one).
            let mut sub = items.clone();
            sub.and_where(item.clone().is_not_null());
            sub.expr(Expr::cust_with_exprs(
                "COALESCE(jsonb_agg($1), '[]'::jsonb)",
                [item.clone()],
            ));
            Expr::cust_with_exprs(
                "(SELECT count(DISTINCT e.value) \
                 FROM jsonb_array_elements(COALESCE(jsonb_agg($1), '[]'::jsonb)) AS a, \
                 jsonb_array_elements(a.value) AS e)",
                [Expr::from(sub)],
            )
        }
        AggFunc::Count => Expr::cust_with_exprs("COALESCE(sum($1), 0)::int8", [count()]),
        AggFunc::Sum => Expr::from(Func::sum(sum())),
        AggFunc::Min => Expr::from(Func::min(per_row(Expr::from(Func::min(item.clone()))))),
        AggFunc::Max => Expr::from(Func::max(per_row(Expr::from(Func::max(item.clone()))))),
        // NOTE: QUERY master03 §AVG lets the input type "determine the return type";
        // the mean stays numeric, since an integer mean would truncate a clinical value.
        AggFunc::Avg => Expr::cust_with_exprs("sum($1) / NULLIF(sum($2), 0)", [sum(), count()]),
    }
}

/// The column names of a shared walk's `LATERAL` ([`Builder::shared_walk`]).
const SHARED_MIN: &str = "min";
const SHARED_MAX: &str = "max";
const SHARED_SUM: &str = "sum";
const SHARED_COUNT: &str = "count";

/// One walk the aggregates of a statement share: the path, its mode and the
/// alias of the `LATERAL` that aggregates its items per row.
#[derive(Debug, Clone)]
pub(super) struct SharedWalk {
    target: PathTarget,
    mode: ValueMode,
    alias: String,
}

impl SharedWalk {
    /// The aggregate `func` across the rows of the per-row aggregates, as
    /// [`aggregate_over_items`] combines them.
    fn aggregate(&self, func: AggFunc) -> Expr {
        let column = |name: &str| super::expr::derived_col(&self.alias, name);
        match func {
            AggFunc::Count => {
                Expr::cust_with_exprs("COALESCE(sum($1), 0)::int8", [column(SHARED_COUNT)])
            }
            AggFunc::Sum => Expr::from(Func::sum(column(SHARED_SUM))),
            AggFunc::Min => Expr::from(Func::min(column(SHARED_MIN))),
            AggFunc::Max => Expr::from(Func::max(column(SHARED_MAX))),
            AggFunc::Avg => Expr::cust_with_exprs(
                "sum($1) / NULLIF(sum($2), 0)",
                [column(SHARED_SUM), column(SHARED_COUNT)],
            ),
        }
    }
}

/// The mode an aggregate `func` reads its argument `target` in.
fn aggregate_mode(func: AggFunc, target: &PathTarget) -> ValueMode {
    match func {
        AggFunc::Count => ValueMode::Projection,
        // MIN/MAX preserve the argument leaf's own
        // comparison type — "Input values type should be
        // either String, Date, Time, Integer or Real, and it
        // will also determine the return type" (QUERY master03
        // §MIN, §MAX) — never a forced numeric magnitude.
        AggFunc::Min | AggFunc::Max => ValueMode::Value(order_coercion(target)),
        // SUM/AVG accept Integer/Real only (§SUM, §AVG); the
        // analyzer rejects a non-numeric leaf, and a mixed-type leaf adds
        // only numbers and amounts, refusing any other value it meets.
        AggFunc::Sum | AggFunc::Avg if order_coercion(target) == Coercion::Raw => {
            ValueMode::RawAmount
        }
        AggFunc::Sum | AggFunc::Avg => ValueMode::Value(Coercion::Magnitude),
    }
}

/// Build the built-in aggregate expression (QUERY master03 §Aggregate functions).
/// The typed `Func` aggregates render `COUNT/MIN/MAX/SUM/AVG` and
/// `COUNT(*)`/`COUNT(DISTINCT …)` through the typed API.
fn aggregate_expr(func: AggFunc, inner: Option<Expr>, distinct: bool) -> Expr {
    match (func, inner) {
        // `COUNT(1)` is identical to `COUNT(*)` in Postgres (the sea-query
        // documented idiom for a count-all).
        (AggFunc::Count, None) => Expr::from(Func::count(Expr::val(1))),
        (AggFunc::Count, Some(e)) if distinct => Expr::from(Func::count_distinct(e)),
        (AggFunc::Count, Some(e)) => Expr::from(Func::count(e)),
        (AggFunc::Min, Some(e)) => Expr::from(Func::min(e)),
        (AggFunc::Max, Some(e)) => Expr::from(Func::max(e)),
        (AggFunc::Sum, Some(e)) => Expr::from(Func::sum(e)),
        (AggFunc::Avg, Some(e)) => Expr::from(Func::avg(e)),
        // MIN/MAX/SUM/AVG always carry an argument (grammar-enforced).
        (_, None) => Expr::val(Option::<i64>::None),
    }
}

/// A best-effort AQL path string for a `RESULT_SET` column's `path`
/// (ITS-REST 1.1.0 `RESULT_SET_COLUMN.path`).
/// The node-store leaf a path reads through bound structure steps, with
/// whether it is rooted at `EHR_STATUS`; version, EHR and attestation paths
/// bind no step.
pub(super) fn bindable_leaf(target: &PathTarget) -> Option<(bool, LeafPath)> {
    match target {
        PathTarget::Data(leaf) => Some((false, (**leaf).clone())),
        PathTarget::EhrStatus(leaf) => Some((true, (**leaf).clone())),
        PathTarget::Version { .. } | PathTarget::Ehr { .. } | PathTarget::Attestations { .. } => {
            None
        }
    }
}

fn target_path_string(target: &PathTarget) -> Option<String> {
    match target {
        PathTarget::Data(leaf) => Some(leaf_path_string(leaf)),
        // EHR / VERSION / EHR_STATUS columns carry their `path` from the query
        // text (`SelectColumn.path`), which the caller prefers; this fallback is
        // unused for them (a leaf under EHR_STATUS is rooted below `ehr_status`,
        // so its bare leaf path would omit that prefix).
        PathTarget::Version { .. }
        | PathTarget::Ehr { .. }
        | PathTarget::EhrStatus(_)
        | PathTarget::Attestations { .. } => None,
    }
}

/// Reads a JSON `null` fragment value as SQL `NULL`: QUERY master03
/// §Aggregate functions, "Unless specified otherwise, these functions ignore
/// `NULL` input values", and a stored `null` is no input value.
fn json_null_is_null(value: Expr) -> Expr {
    Expr::cust_with_exprs("NULLIF($1, 'null'::jsonb)", [value])
}

impl Builder<'_> {
    /// The aggregate `func` over `arg`, `COUNT(*)` without one (QUERY
    /// master03 §Aggregate functions).
    ///
    /// # Errors
    /// [`AqlError`] from lowering the argument.
    pub(super) fn aggregate_value(
        &mut self,
        func: AggFunc,
        arg: Option<&PathTarget>,
        distinct: bool,
    ) -> Result<Expr, AqlError> {
        match arg {
            None => Ok(aggregate_expr(func, None, distinct)),
            Some(target) => self.aggregate_over(func, target, distinct),
        }
    }

    /// The aggregate `func` over the values of `target` (QUERY master03
    /// §Aggregate functions).
    ///
    /// # Errors
    /// [`AqlError`] from lowering the argument.
    fn aggregate_over(
        &mut self,
        func: AggFunc,
        target: &PathTarget,
        distinct: bool,
    ) -> Result<Expr, AqlError> {
        let mode = aggregate_mode(func, target);
        let count = matches!(func, AggFunc::Count);
        if !count
            && !distinct
            && self.walk_shared(target, mode)
            && let Some(shared) = self.shared_walk(target, mode)?
        {
            return Ok(shared.aggregate(func));
        }
        if count && !distinct && self.root_node_elided(target) {
            // NOTE: QUERY master03 §COUNT counts the objects that are there, and
            // the spine row of a version whose root node is elided is one.
            return Ok(aggregate_expr(func, None, false));
        }
        // A plain count only asks whether each object is there;
        // a DISTINCT count compares the objects themselves.
        self.presence_only = count && !distinct;
        let walk = self.leaf_items(target, mode);
        self.presence_only = false;
        if let Some(mut walk) = walk? {
            if let Some(filter) = self.where_filter_for(&walk)? {
                walk.sub.and_where(filter);
            }
            let item = if count {
                json_null_is_null(walk.item.clone())
            } else {
                walk.item.clone()
            };
            Ok(aggregate_over_items(func, distinct, &walk.sub, &item))
        } else {
            self.presence_only = count && !distinct;
            let value = self.value_expr(target, mode);
            self.presence_only = false;
            let value = value?;
            let value = if count && self.reads_fragment(target, mode) {
                json_null_is_null(value)
            } else {
                value
            };
            Ok(aggregate_expr(func, Some(value), distinct))
        }
    }

    /// Whether two or more of the per-row aggregates the SELECT reads walk
    /// `target` under `mode`: an `AVG` reads its walk twice.
    fn walk_shared(&self, target: &PathTarget, mode: ValueMode) -> bool {
        let reads: usize = self
            .ir
            .select
            .iter()
            .map(|column| match &column.value {
                SelectValue::Aggregate {
                    func,
                    arg: Some(arg),
                    distinct: false,
                } if *func != AggFunc::Count
                    && arg == target
                    && aggregate_mode(*func, arg) == mode =>
                {
                    if *func == AggFunc::Avg {
                        2
                    } else {
                        1
                    }
                }
                _ => 0,
            })
            .sum();
        reads > 1
    }

    /// The one `LATERAL` the aggregates over `target` under `mode` share,
    /// joined on first use, or `None` when the path is read without a walk.
    ///
    /// The `LATERAL` aggregates the row's items once into their `MIN`, `MAX`,
    /// `SUM` and `COUNT`, one row for every statement row, and each aggregate
    /// combines its column across the rows as [`aggregate_over_items`] does.
    ///
    /// # Errors
    /// [`AqlError`] from lowering the walk.
    fn shared_walk(
        &mut self,
        target: &PathTarget,
        mode: ValueMode,
    ) -> Result<Option<SharedWalk>, AqlError> {
        if let Some(found) = self
            .shared_walks
            .iter()
            .find(|walk| walk.target == *target && walk.mode == mode)
        {
            return Ok(Some(found.clone()));
        }
        let Some(mut walk) = self.leaf_items(target, mode)? else {
            return Ok(None);
        };
        if let Some(filter) = self.where_filter_for(&walk)? {
            walk.sub.and_where(filter);
        }
        let alias = format!("ag{}", self.next_ctr());
        let mut sub = walk.sub;
        for (name, agg) in [
            (SHARED_MIN, Func::min(walk.item.clone())),
            (SHARED_MAX, Func::max(walk.item.clone())),
            (SHARED_SUM, Func::sum(walk.item.clone())),
            (SHARED_COUNT, Func::count(walk.item.clone())),
        ] {
            sub.expr_as(Expr::from(agg), Alias::new(name));
        }
        if self.streaming {
            self.q.join_lateral(
                sea_query::JoinType::Join,
                sub,
                Alias::new(alias.as_str()),
                Expr::val(true),
            );
        } else {
            self.q.from_function(
                Func::cust(Alias::new("LATERAL")).arg(Expr::from(sub)),
                Alias::new(alias.as_str()),
            );
        }
        let shared = SharedWalk {
            target: target.clone(),
            mode,
            alias,
        };
        self.shared_walks.push(shared.clone());
        Ok(Some(shared))
    }

    /// Whether `target` is the whole streaming root object and the plan
    /// elided its node row (`Builder::stream_root`), so a version row stands
    /// for it.
    fn root_node_elided(&self, target: &PathTarget) -> bool {
        let PathTarget::Data(leaf) = target else {
            return false;
        };
        let source = leaf.source.0;
        self.vo_alias.contains_key(&source)
            && !self.node_alias.contains_key(&source)
            && super::stream::is_whole_root_object(target, source)
    }

    /// Whether `target` is read as a jsonb fragment value (a data path that is
    /// neither uid synthesis nor a promoted column).
    fn reads_fragment(&mut self, target: &PathTarget, mode: ValueMode) -> bool {
        match target {
            PathTarget::Data(leaf) | PathTarget::EhrStatus(leaf) => {
                !self.has_column_read(leaf, mode)
            }
            PathTarget::Attestations { .. } => true,
            PathTarget::Version { .. } | PathTarget::Ehr { .. } => false,
        }
    }
}

/// The distinct EHRs `ehr` names among the rows an aggregate reads, as an
/// array, each only where `held` holds when one is given (#5639).
fn contributing(ehr: Expr, held: Option<Expr>) -> Expr {
    match held {
        None => Expr::cust_with_exprs(
            "array_agg(DISTINCT $1) FILTER (WHERE $2 IS NOT NULL)",
            [ehr.clone(), ehr],
        ),
        Some(held) => Expr::cust_with_exprs(
            "array_agg(DISTINCT $1) FILTER (WHERE $2 IS NOT NULL AND $3)",
            [ehr.clone(), ehr, held],
        ),
    }
}
