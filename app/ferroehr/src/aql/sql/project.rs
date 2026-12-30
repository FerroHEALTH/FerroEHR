// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The projected cells rendered in Rust: the statement returns stored and
//! typed values, never a `jsonb` it builds, and the executor writes each cell
//! once ([`crate::aql::exec`]).
//!
//! The name of a node is a column of its row and returns alone. Any other data
//! leaf returns the stored columns of the node row it reads, once per node alias
//! however many cells read it ([`NodeGroup`]); its fragment is rebuilt and its path evaluated in Rust. A VERSION or EHR field, a function
//! and an aggregate return their typed value, a `timestamptz` beside its
//! session offset; a literal returns nothing. A `SELECT DISTINCT` keeps its
//! cells in SQL, where PostgreSQL compares them, and so do a list of
//! attestations, which PostgreSQL aggregates, and a cell read off the element
//! of a list, which PostgreSQL has opened into rows. No openEHR spec governs the
//! projection mechanics: our own design.

use sea_query::Expr;

use crate::aql::error::AqlError;
use crate::aql::ir::{
    Coercion, EhrField, LeafPath, PathTarget, SelectColumn, SelectValue, VersionField,
};
use crate::db::iden::Node;

use super::compact::root_columns;
use super::elements::filtered;
use super::expr::{cast, col, iden, leaf_path_string};
use super::select::aggregate_mode;
use super::{Builder, CellKind, ColumnRender, ColumnSpec, FragmentCell, NodeGroup, ValueMode};

/// A rendered cell: its kind, its SQL columns and its fallback
/// `RESULT_SET` path.
type Rendered = (CellKind, Vec<String>, Option<String>);

impl Builder<'_> {
    /// The cell of SELECT column `i` rendered in Rust, or `None` when the
    /// column keeps its `jsonb` in SQL.
    ///
    /// # Errors
    /// [`AqlError`] from lowering the column's value.
    pub(super) fn rendered_column(
        &mut self,
        i: usize,
        column: &SelectColumn,
    ) -> Result<Option<ColumnSpec>, AqlError> {
        if self.ir.distinct {
            return Ok(None);
        }
        let name = column.alias.clone().unwrap_or_else(|| format!("#{i}"));
        let spec = |kind, sql_cols, path| ColumnSpec {
            name: name.clone(),
            path,
            kind,
            sql_cols,
            reference: None,
        };
        Ok(match &column.value {
            SelectValue::Literal(lit) => {
                Some(spec(CellKind::Literal(lit.clone()), Vec::new(), None))
            }
            SelectValue::Function { func, args } => {
                let expr = self.scalar_fn_expr(*func, args)?;
                Some(spec(
                    CellKind::Column(ColumnRender::Typed),
                    self.typed_columns(i, expr, false),
                    None,
                ))
            }
            SelectValue::Aggregate {
                func,
                arg,
                distinct,
            } => {
                // An instant the server recorded, on a VERSION or an EHR, has no
                // stored text of its own.
                let temporal = arg.as_ref().is_some_and(|target| {
                    aggregate_mode(*func, target) == ValueMode::Value(Coercion::Temporal)
                });
                let expr = self.aggregate_value(*func, arg.as_ref(), *distinct)?;
                let render = if temporal {
                    ColumnRender::Timestamp
                } else {
                    ColumnRender::Typed
                };
                Some(spec(
                    CellKind::Column(render),
                    self.typed_columns(i, expr, temporal),
                    None,
                ))
            }
            SelectValue::Path(target) => self
                .rendered_path(i, target)?
                .map(|(kind, cols, path)| spec(kind, cols, column.path.clone().or(path))),
        })
    }

    /// The cell of a projected path rendered in Rust, with its SQL columns
    /// and its fallback `RESULT_SET` path, or `None` for an attestation path,
    /// a data leaf that crosses a list, whose element is a jsonb PostgreSQL
    /// takes out of it ([`super::elements`]), one with a predicate PostgreSQL
    /// decides, and one with unbound structure steps.
    fn rendered_path(
        &mut self,
        i: usize,
        target: &PathTarget,
    ) -> Result<Option<Rendered>, AqlError> {
        let leaf = match target {
            PathTarget::Data(leaf) => leaf,
            PathTarget::EhrStatus(leaf) => {
                self.ensure_ehr_status_root(leaf.source.0)?;
                leaf
            }
            PathTarget::Version { field, .. } => {
                let temporal = *field == VersionField::TimeCommitted;
                return Ok(Some(self.typed_path(i, target, temporal)?));
            }
            PathTarget::Ehr { field, .. } => {
                let temporal = *field == EhrField::TimeCreated;
                return Ok(Some(self.typed_path(i, target, temporal)?));
            }
            PathTarget::Attestations { .. } => return Ok(None),
        };
        let path = matches!(target, PathTarget::Data(_)).then(|| leaf_path_string(leaf));
        if let Some((uid, whole)) = self.version_uid_text(leaf) {
            let render = if whole {
                ColumnRender::VersionUid
            } else {
                ColumnRender::Typed
            };
            let cols = self.typed_columns(i, uid, false);
            return Ok(Some((CellKind::Column(render), cols, path)));
        }
        if leaf.fragment_multi_valued() || !leaf.fragment.iter().all(filtered) {
            return Ok(None);
        }
        let (start, rest) = self.walk_start(leaf)?;
        if !rest.is_empty() {
            return Ok(None);
        }
        if leaf.root_predicate.is_none()
            && let Some(column) = name_column(leaf)
        {
            let name = format!("col{i}");
            self.node_cell(&start, col(&start, column), &name);
            let read = CellKind::Column(ColumnRender::Typed);
            return Ok(Some((read, vec![name], path)));
        }
        let mut sql_cols = Vec::new();
        let guarded = match &leaf.root_predicate {
            Some(pred) => {
                let src = self.source_node(leaf.source.0)?;
                let cond = self
                    .node_constraint_conds(&src, pred)?
                    .into_iter()
                    .reduce(sea_query::ExprTrait::and);
                if let Some(cond) = cond {
                    let alias = format!("col{i}");
                    self.q.expr_as(cond, iden(alias.as_str()));
                    sql_cols.push(alias);
                }
                !sql_cols.is_empty()
            }
            None => false,
        };
        let program = self.fragment_program(&leaf.fragment)?;
        let group = self.node_group(&start);
        let cell = FragmentCell {
            group,
            path: program,
            guarded,
        };
        Ok(Some((CellKind::Fragment(cell), sql_cols, path)))
    }

    /// The typed columns of a VERSION or EHR field.
    fn typed_path(
        &mut self,
        i: usize,
        target: &PathTarget,
        temporal: bool,
    ) -> Result<Rendered, AqlError> {
        let expr = self.value_expr(target, ValueMode::Projection)?;
        let render = if temporal {
            ColumnRender::Timestamp
        } else {
            ColumnRender::Typed
        };
        Ok((
            CellKind::Column(render),
            self.typed_columns(i, expr, temporal),
            None,
        ))
    }

    /// Selects `expr` as column `col{i}` and, for a `timestamptz`, its
    /// session offset in seconds as `col{i}_tz`.
    fn typed_columns(&mut self, i: usize, expr: Expr, temporal: bool) -> Vec<String> {
        let value = format!("col{i}");
        let mut cols = Vec::with_capacity(2);
        if temporal {
            let offset = format!("col{i}_tz");
            self.q.expr_as(
                cast(
                    Expr::cust_with_exprs("extract(timezone FROM $1)", [expr.clone()]),
                    "int4",
                ),
                iden(offset.as_str()),
            );
            self.q.expr_as(expr, iden(value.as_str()));
            cols.push(value);
            cols.push(offset);
        } else {
            self.q.expr_as(expr, iden(value.as_str()));
            cols.push(value);
        }
        cols
    }

    /// The index of the node group of `alias`, selecting its columns on
    /// first use, its `data` without the `items` of a `FOLDER` when the request
    /// may not read them all: no cell reads them there, since a path into them
    /// opens the list in SQL ([`super::folder_refs`]).
    fn node_group(&mut self, alias: &str) -> usize {
        if let Some(at) = self.node_groups.iter().position(|(held, _)| held == alias) {
            return at;
        }
        let at = self.node_groups.len();
        let root = self.root_version_alias(alias);
        let (version_uid, template_id) = root_columns(alias, root.as_deref());
        let mut columns = super::expr::node_columns(
            alias,
            cast(col(alias, Node::ValueNum), "text"),
            version_uid,
            template_id,
        );
        if self.folder_refs().is_some()
            && let Some(data) = columns.first_mut()
        {
            *data = super::folder_refs::without_items(alias, data);
        }
        for (n, expr) in columns.into_iter().enumerate() {
            let name = format!("g{at}_{n}");
            self.node_cell(alias, expr, &name);
        }
        self.node_groups.push((
            alias.to_owned(),
            NodeGroup {
                first: format!("g{at}_0"),
            },
        ));
        at
    }

    /// Selects `expr`, read off the node row `alias`, as `name`, after the page
    /// when the row binds there.
    fn node_cell(&mut self, alias: &str, expr: Expr, name: &str) {
        match self
            .deferred
            .as_mut()
            .filter(|deferred| deferred.binds(alias))
        {
            Some(deferred) => deferred.cell(expr, name),
            None => {
                self.q.expr_as(expr, iden(name));
            }
        }
    }
}

/// The column of a node row that holds the string `leaf` reads, for the value
/// and the code of the node's name.
///
/// Every row holds them as its fragment states them, so a cell of one needs
/// neither the fragment nor the columns that rebuild it (#8471).
fn name_column(leaf: &LeafPath) -> Option<Node> {
    if leaf.fragment.iter().any(|step| step.predicate.is_some()) {
        return None;
    }
    let names: Vec<&str> = leaf
        .fragment
        .iter()
        .map(|step| step.name.as_str())
        .collect();
    match names.as_slice() {
        ["name", "value"] => Some(Node::Name),
        ["name", "defining_code", "code_string"] => Some(Node::NameCode),
        ["name", "defining_code", "terminology_id", "value"] => Some(Node::NameTerminology),
        _ => None,
    }
}
