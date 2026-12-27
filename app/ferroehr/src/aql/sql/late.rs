// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version and root rows a sorted page over named EHRs reads after its
//! sort (#7713).
//!
//! A streaming statement over the EHRs it names that sorts its
//! `LATEST_VERSION` roots by a promoted column reads every current root's
//! version row and root node row, though it returns only the page. When the
//! root carries no condition but its type, the statement has no WHERE clause
//! and every SELECT column reads the root, the page is taken from the head
//! rows, which hold the latest version's kind, owner, tier and lifecycle state
//! (`vo_head`), joined to the root keys `idx_node_hot_ehr_entry` holds, read
//! index-only. The version row and the root row are then read by key for the
//! page's rows alone, and every cell is selected after the page
//! ([`super::defer`]):
//!
//! `SELECT "dq".*, <the cells> FROM (<the page>) AS "dq" JOIN LATERAL
//! (<the version row>) AS "v1" … JOIN LATERAL (<the root row>) AS "n1" …`.
//!
//! No openEHR spec governs the join mechanics: our own design.

use sea_query::{
    Asterisk, Expr, ExprTrait as _, JoinType, Order, Query, SelectExpr, SelectStatement,
};

use crate::aql::error::SqlError;
use crate::aql::ir::{NodeConstraint, PathTarget, RmSource, SelectValue, VersionScope};
use crate::db::iden::{Node, VersionRow};
use crate::storage::access_projection::POLICY_REVISIONS;

use super::anchor::ValueAnchor;
use super::defer::{PARENT_KEY, bound_rows};
use super::entry::{Entry, SUBTREE_AGG, SUBTREE_ROWS, ehr_type_indexed};
use super::expr::{col, derived_col, hot, iden, order_coercion};
use super::stream::{StreamPlan, subtree_rows};
use super::value::promoted_column;
use super::{
    ACCESS_EHR_PREFIX, ACCESS_SETTLED_PREFIX, ACCESS_SV_PREFIX, ACCESS_VO_PREFIX, Builder,
    DEFINITION_REVISION_COL, ORDER_KEY_PREFIX, PARTY_REVISIONS_COL, POLICY_REVISION_COL, ValueMode,
};

/// The hidden columns that carry the version row's key through the page.
const VERSION_KEY: [(VersionRow, &str); 2] = [
    (VersionRow::VoId, "dv_vo"),
    (VersionRow::SysVersion, "dv_sv"),
];

/// The prefixes of the hidden columns the page keeps: what the access record
/// and the sort read off it.
const KEPT_PREFIXES: [&str; 5] = [
    ACCESS_EHR_PREFIX,
    ACCESS_SETTLED_PREFIX,
    ACCESS_VO_PREFIX,
    ACCESS_SV_PREFIX,
    ORDER_KEY_PREFIX,
];

/// The revision columns the page keeps.
const KEPT: [&str; 4] = [
    POLICY_REVISION_COL,
    DEFINITION_REVISION_COL,
    PARTY_REVISIONS_COL,
    POLICY_REVISIONS,
];

/// The alias of the root's own read under its key ([`Late::bind_root`]).
const SCAN: &str = "x";

/// The column that orders that read's rows.
const SCAN_ORDER: &str = "o";

/// The one step bound after the page under the late root whose row the
/// root's own read holds ([`Late::bind_root`]): a single-valued step, so the
/// read stops at its second row.
#[derive(Debug)]
pub(super) struct Joint {
    /// The step's alias.
    pub(super) alias: String,
    /// The condition on a row of the root's read ([`Late::scanned`]).
    pub(super) scan: Expr,
    /// The condition on a row of the rows that read holds.
    pub(super) elem: Expr,
}

/// The version alias and the root alias of a page whose rows bind after its
/// sort.
#[derive(Debug, Clone)]
pub(super) struct Late {
    /// The spine's version alias.
    version: String,
    /// The root's node alias.
    root: String,
}

impl Late {
    /// The late rows of the spine `version` and the root source `root`.
    pub(super) fn new(version: &str, root: usize) -> Self {
        Self {
            version: version.to_owned(),
            root: format!("n{root}"),
        }
    }

    /// The root's node alias.
    pub(super) fn root(&self) -> &str {
        &self.root
    }

    /// Selects the version row's key into `page`.
    pub(super) fn carry(&self, page: &mut SelectStatement) {
        for (column, name) in VERSION_KEY {
            page.expr_as(col(&self.version, column), iden(name));
        }
    }

    /// Binds the version row of each of `page`'s rows into `outer`, under the
    /// spine's alias.
    pub(super) fn bind_version(&self, outer: &mut SelectStatement, page: &str) {
        let inner = format!("{}_l", self.version);
        let mut on = hot(&inner, VersionRow::Tier);
        for (column, name) in VERSION_KEY {
            on = on.and(col(&inner, column).eq(derived_col(page, name)));
        }
        outer.join_lateral(
            JoinType::Join,
            bound_rows(VersionRow::Table, &inner, on),
            iden(&self.version),
            Expr::val(true),
        );
    }

    /// The alias of the root's key after the page, which a [`Joint`] step
    /// names as its parent.
    pub(super) fn keys(&self) -> String {
        format!("{}_k", self.root)
    }

    /// The alias of a node row of the root's own read.
    pub(super) fn scanned(&self) -> String {
        format!("{}_r", self.root)
    }

    /// Binds the root node row of each of `page`'s rows into `outer`, under
    /// the root's alias, by the hidden key columns `key` names
    /// ([`PARENT_KEY`]); with `joint`, that step's row comes from the same
    /// read of `node_hot_pkey`, the root's range up to the step's row, and is
    /// bound under its own alias.
    pub(super) fn bind_root(
        &self,
        outer: &mut SelectStatement,
        page: &str,
        key: &str,
        joint: Option<Joint>,
    ) {
        let k = self.keys();
        let mut keys = Query::select();
        for (column, suffix) in PARENT_KEY {
            keys.expr_as(derived_col(page, &format!("{key}_{suffix}")), column);
        }
        outer.join_lateral(JoinType::Join, keys, iden(&k), Expr::val(true));
        let inner = format!("{}_l", self.root);
        let Some(joint) = joint else {
            let on = hot(&inner, Node::Tier)
                .and(col(&inner, Node::VoId).eq(col(&k, Node::VoId)))
                .and(col(&inner, Node::SysVersion).eq(col(&k, Node::SysVersion)))
                .and(col(&inner, Node::Num).eq(col(&k, Node::Num)));
            let rows = bound_rows(Node::Table, &inner, on);
            outer.join_lateral(JoinType::Join, rows, iden(&self.root), Expr::val(true));
            return;
        };
        let r = self.scanned();
        // NOTE: our own design (#7713), a CASE keeps the two rows one condition, so the
        // planner reads the range in key order and stops at the LIMIT, not a bitmap union.
        let held: Expr = Expr::case(col(&r, Node::Num).eq(col(&k, Node::Num)), true)
            .finally(joint.scan)
            .into();
        let mut scan = Query::select();
        scan.expr_as(Expr::col(iden(&r)), iden(&r))
            .expr_as(col(&r, Node::Num), iden(SCAN_ORDER))
            .from_as(Node::Table, iden(&r))
            .and_where(hot(&r, Node::Tier))
            .and_where(col(&r, Node::VoId).eq(col(&k, Node::VoId)))
            .and_where(col(&r, Node::SysVersion).eq(col(&k, Node::SysVersion)))
            .and_where(col(&r, Node::Num).gte(col(&k, Node::Num)))
            .and_where(held)
            .order_by((iden(&r), Node::Num), Order::Asc)
            .limit(2);
        let read = format!("{}_t", self.root);
        let mut rows = Query::select();
        rows.expr_as(
            Expr::cust_with_exprs(
                SUBTREE_AGG,
                [derived_col(SCAN, &r), derived_col(SCAN, SCAN_ORDER)],
            ),
            iden(SUBTREE_ROWS),
        )
        .from_subquery(scan, iden(SCAN));
        outer.join_lateral(JoinType::Join, rows, iden(&read), Expr::val(true));
        let mut root = Query::select();
        root.column((iden(&inner), Asterisk))
            .from_function(subtree_rows(&read), iden(&inner))
            .and_where(col(&inner, Node::Num).eq(col(&k, Node::Num)));
        outer.join_lateral(JoinType::Join, root, iden(&self.root), Expr::val(true));
        let n = format!("{}_n", joint.alias);
        let mut step = Query::select();
        step.column((iden(&n), Asterisk))
            .from_function(subtree_rows(&read), iden(&n))
            .and_where(joint.elem)
            .limit(1);
        outer.join_lateral(
            JoinType::LeftJoin,
            step,
            iden(&joint.alias),
            Expr::val(true),
        );
    }
}

/// Takes the cells out of `page`, each with its alias, in order, and leaves
/// the hidden columns the access record and the sort read.
///
/// # Errors
/// [`SqlError::Unsupported`] for a column with no alias or a window, which no
/// projection selects.
pub(super) fn split(page: &mut SelectStatement) -> Result<Vec<(Expr, String)>, SqlError> {
    let mut selects: Vec<SelectExpr> = Vec::new();
    page.exprs_mut_for_each(|select| selects.push(select.clone()));
    page.clear_selects();
    let mut cells = Vec::new();
    for select in selects {
        let alias = match (&select.alias, &select.window) {
            (Some(alias), None) => alias.inner().into_owned(),
            _ => {
                return Err(SqlError::Unsupported(
                    "a page column with no alias or with a window".to_owned(),
                ));
            }
        };
        let kept = KEPT_PREFIXES.iter().any(|prefix| alias.starts_with(prefix))
            || KEPT.contains(&alias.as_str());
        if kept {
            page.expr(select);
        } else {
            cells.push((select.expr, alias));
        }
    }
    Ok(cells)
}

impl Builder<'_> {
    /// What the spine `v` of `plan` over the root `root` reads in place of
    /// the named EHRs' version rows when neither an anchor of `anchors` nor
    /// `entry` leads it: their heads alone ([`Builder::reads_heads_alone`]),
    /// or their heads with the version and root rows read after the page.
    pub(super) fn spine_reads(
        &self,
        plan: &StreamPlan,
        root: &RmSource,
        v: &str,
        anchors: &[ValueAnchor],
        entry: Option<&(Entry, ValueAnchor)>,
    ) -> (bool, Option<Late>) {
        if !anchors.is_empty() || entry.is_some() {
            return (false, None);
        }
        if self.reads_heads_alone(plan, root) {
            return (true, None);
        }
        (
            false,
            self.late_eligible(plan, root)
                .then(|| Late::new(v, plan.root())),
        )
    }

    /// Whether the streaming statement of `plan` over the root `root` reads
    /// its version and root rows after its page ([`Late`]): a
    /// `LATEST_VERSION` root of an indexed type with no other condition, no
    /// contained source, no WHERE clause, no `DISTINCT`, a `LIMIT`, every
    /// SELECT column a path of the root's own data through single-valued
    /// steps and no list, which all bind after the page, and every sort key a promoted
    /// column of the root.
    fn late_eligible(&self, plan: &StreamPlan, root: &RmSource) -> bool {
        let ir = self.ir;
        let of_root = |target: &PathTarget| {
            matches!(target, PathTarget::Data(leaf)
                if leaf.source.0 == plan.root()
                    && !leaf.is_whole_object()
                    && leaf.root_predicate.is_none()
                    && !leaf.fragment_multi_valued()
                    && leaf.anchor.iter().all(|step| !step.multi_valued))
        };
        matches!(root.scope, VersionScope::Latest)
            && plan.bare()
            && root.constraint == NodeConstraint::default()
            && ehr_type_indexed(&root.rm_type)
            && ir.filter.is_none()
            && !ir.distinct
            && self.ctx.limit.is_some()
            && !ir.order_by.is_empty()
            && ir
                .select
                .iter()
                .all(|column| matches!(&column.value, SelectValue::Path(target) if of_root(target)))
            && ir.order_by.iter().all(|key| match &key.path {
                PathTarget::Data(leaf) if of_root(&key.path) => {
                    let mode = ValueMode::Value(order_coercion(&key.path));
                    promoted_column(ir, leaf, mode).is_some()
                }
                _ => false,
            })
    }
}
