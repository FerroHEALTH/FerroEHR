// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The page of a population statement that sorts its compositions by their
//! start time (#8471).
//!
//! `idx_node_hot_composition_start` holds the `COMPOSITION` roots in that
//! order, and every current version shows at most one row of it. So the
//! statement walks the index and reads the head, the version and the EHR of
//! each root by their keys, until the page is full:
//!
//! `FROM (<the roots in the order of the first sort key>) AS "n1" JOIN LATERAL
//! (<its head>) … JOIN LATERAL (<its version>) … JOIN LATERAL (<its EHR>) …`.
//!
//! Each item stands behind an `OFFSET 0` fence and names the one before it, so
//! PostgreSQL joins them in this order alone. As one flat join it chose the
//! order by its estimate of the joined heads and versions, and under statistics
//! older than the store it read every version for a page of ten.
//!
//! The walk passes the roots that are superseded, hidden or withheld, so it is
//! taken only where most roots are served: for a statement with no condition of
//! its own, asked by a caller who reads an EHR that carries no settings. No
//! openEHR spec governs access paths: our own design.

use sea_query::{Asterisk, Expr, ExprTrait as _, JoinType, Order, Query};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{
    EhrConstraint, NodeConstraint, PathTarget, QueryDomain, QueryIr, RmSource, Source, VersionScope,
};
use crate::db::iden::{Ehr, Node, VersionRow, VoHead};

use super::expr::{col, hot_unaliased, iden, type_cond};
use super::head::head_alias;
use super::stream::StreamPlan;
use super::value::promoted_column;
use super::{Builder, SqlCtx, ValueMode};

/// The order in which the statement of `plan` walks the start times, or `None`
/// when it is no such page.
pub(super) fn walked(ir: &QueryIr, ctx: &SqlCtx, plan: &StreamPlan) -> Option<Order> {
    let unconfined = ctx.caseload.is_none()
        && ctx.composition_reads.every()
        && ctx
            .ehr_access
            .groups()
            .is_none_or(|groups| groups.default.is_none() && groups.confined.is_none());
    let page = ir.domain == QueryDomain::Clinical
        && ctx.limit.is_some()
        && ctx.ehr_ids.is_empty()
        && ir.filter.is_none()
        && !ir.distinct
        && !ir.aggregates();
    let unconditional = plan.bare()
        && ir.sources.iter().all(|source| match source {
            Source::Rm(root) => {
                root.constraint == NodeConstraint::default()
                    && matches!(root.scope, VersionScope::Latest)
            }
            Source::Ehr(ehr) => ehr.constraint == EhrConstraint::default(),
            Source::Version(_) => false,
        });
    if !(unconfined && page && unconditional) {
        return None;
    }
    let key = ir.order_by.first()?;
    let PathTarget::Data(leaf) = &key.path else {
        return None;
    };
    let column = promoted_column(ir, leaf, ValueMode::Value(key.path.coercion()))?;
    (leaf.source.0 == plan.root() && matches!(column, Node::ContextStart)).then_some(
        if key.ascending {
            Order::Asc
        } else {
            Order::Desc
        },
    )
}

impl Builder<'_> {
    /// Emits the walk of the roots `source`, a `COMPOSITION`, in `order` as the
    /// node alias `root`, and the head and version rows `v` of each.
    ///
    /// # Errors
    /// [`AqlError`] from the type condition's lowering.
    pub(super) fn walk_newest(
        &mut self,
        (root, source): (&str, &RmSource),
        v: &str,
        order: Order,
    ) -> Result<(), AqlError> {
        let of_type = type_cond(root, &source.rm_type)?.ok_or_else(|| {
            SqlError::Unsupported("a walk of the start times with no root type".to_owned())
        })?;
        let mut roots = Query::select();
        roots
            .column((iden(root), Asterisk))
            .from_as(Node::Table, iden(root))
            .and_where(super::expr::hot(root, Node::Tier))
            .and_where(of_type)
            .and_where(col(root, Node::Num).eq(Expr::val(0)))
            .order_by((iden(root), Node::ContextStart), order)
            .offset(0);
        self.q.from_subquery(roots, iden(root));

        let h = head_alias(v).into_owned();
        let mut head = Query::select();
        head.column(Asterisk)
            .from(VoHead::Table)
            .and_where(Expr::col(VoHead::VoId).eq(col(root, Node::VoId)))
            .and_where(Expr::col(VoHead::TrunkHeadContentKey).eq(col(root, Node::SysVersion)))
            .offset(0);
        self.q
            .join_lateral(JoinType::Join, head, iden(&h), Expr::val(true));

        let mut version = Query::select();
        version
            .column(Asterisk)
            .from(VersionRow::Table)
            .and_where(hot_unaliased())
            .and_where(Expr::col(VersionRow::VoId).eq(col(&h, VoHead::VoId)))
            .and_where(Expr::col(VersionRow::SysVersion).eq(col(&h, VoHead::TrunkHeadSysVersion)))
            .offset(0);
        self.q
            .join_lateral(JoinType::Join, version, iden(v), Expr::val(true));
        self.joined_heads.insert(h);
        self.newest = true;
        Ok(())
    }

    /// Joins the `ehr` row `e` of the walked version `v` by its key.
    pub(super) fn join_walked_ehr(&mut self, e: &str, v: &str) {
        let mut ehr = Query::select();
        ehr.column(Asterisk)
            .from(Ehr::Table)
            .and_where(Expr::col(Ehr::Id).eq(col(v, VersionRow::EhrId)))
            .offset(0);
        self.q
            .join_lateral(JoinType::Join, ehr, iden(e), Expr::val(true));
    }
}
