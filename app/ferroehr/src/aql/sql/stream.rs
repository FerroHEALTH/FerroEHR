// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The streaming FROM shape for a LIMIT-bearing, unordered query: the
//! eligible linear containment chain ([`streaming_plan`]) and its lowering
//! onto the version spine ([`Builder::build_from_streaming`]), with every
//! node source a `LATERAL` off that spine. No openEHR spec governs the join
//! mechanics: our own design.

use openehr_query::lexer::CompOp;
use sea_query::{Alias, Asterisk, Expr, ExprTrait as _, JoinType, Query};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{
    self, AggFunc, Contained, ContainsTree, EhrField, LeafPath, Link, Operand, PathTarget, QueryIr,
    RmSource, SelectValue, Source, TypedLit, VersionScope,
};
use crate::db::iden::{Ehr, Node, VersionRow, VoHead};

use super::anchor::ValueAnchor;
use super::entry::Entry;
use super::expr::{col, hot, hot_unaliased};
use super::from::{is_vo_root_type, strict_descendant};
use super::head::{head_alias, node_key};
use super::{Builder, SqlCtx};

/// The streaming-shape plan: the linear containment chain eligible for the
/// LIMIT-streaming FROM (see [`Builder::build_from_streaming`]).
#[derive(Debug)]
pub(super) struct StreamPlan {
    /// The enclosing `EHR` source, when present.
    ehr: Option<usize>,
    /// The single versioned-object-root RM source.
    root: usize,
    /// Contained content sources as `(source id, parent source id)`,
    /// pre-order.
    contained: Vec<(usize, usize)>,
}

impl StreamPlan {
    /// The contained content sources as `(source id, parent source id)`, in
    /// pre-order.
    pub(super) fn contained(&self) -> &[(usize, usize)] {
        &self.contained
    }

    /// Whether the query only counts the root objects of this chain: every
    /// SELECT column is `COUNT(*)` or a plain `COUNT` of the whole root, and
    /// nothing is contained below the root. Such a count reads the version
    /// spine alone (QUERY master03 §COUNT), which the flat shape cannot
    /// skip.
    pub(super) fn counts_roots(&self, ir: &QueryIr) -> bool {
        self.contained.is_empty()
            && !ir.distinct
            && !ir.select.is_empty()
            && ir.select.iter().all(|column| match &column.value {
                SelectValue::Aggregate {
                    func: AggFunc::Count,
                    arg: None,
                    ..
                } => true,
                SelectValue::Aggregate {
                    func: AggFunc::Count,
                    arg: Some(target),
                    distinct: false,
                } => is_whole_root_object(target, self.root),
                _ => false,
            })
    }

    /// Whether the chain's `EHR` source is pinned to one EHR by an
    /// `ehr_id/value` equality, in its own predicate (`EHR e[ehr_id/value=$id]`)
    /// or in a top-level conjunct of the WHERE clause. Such a query reads the
    /// versions of one EHR, which the spine enters through the `ehr_id` index,
    /// so it streams whatever its `ORDER BY`, `DISTINCT` or aggregates. No
    /// openEHR spec governs the shape selection: our own design.
    pub(super) fn pins_one_ehr(&self, ir: &QueryIr) -> bool {
        let Some(ehr) = self.ehr else {
            return false;
        };
        let in_predicate = matches!(ir.sources.get(ehr), Some(Source::Ehr(src))
            if src.predicates.iter().any(|p| p.field == EhrField::EhrId && p.op == CompOp::Eq));
        in_predicate
            || ir
                .filter
                .as_ref()
                .is_some_and(|f| conjunct_pins_ehr(f, ehr))
    }
}

/// Whether a top-level conjunct of `filter` is `<ehr>/ehr_id/value = <value>`
/// on the `EHR` source `ehr`, with a string literal or a parameter as value
/// (QUERY `AqlParser.g4` `identifiedExpr`: the path is the left operand).
fn conjunct_pins_ehr(filter: &ir::Expr, ehr: usize) -> bool {
    match filter {
        ir::Expr::And(a, b) => conjunct_pins_ehr(a, ehr) || conjunct_pins_ehr(b, ehr),
        ir::Expr::Compare {
            lhs:
                Operand::Path(PathTarget::Ehr {
                    source,
                    field: EhrField::EhrId | EhrField::Whole,
                }),
            op: CompOp::Eq,
            rhs: Operand::Literal(TypedLit::String(_)) | Operand::Param(_),
            ..
        } => source.0 == ehr,
        _ => false,
    }
}

/// Extract the streaming-eligible containment chain, or `None` when the
/// tree needs the general flat shape: `OR`/`NOT CONTAINS` branches,
/// `VERSION` sources, a bare `EHR` with no versioned-object root, nested
/// versioned-object roots (a second version group), or an untyped root.
pub(super) fn streaming_plan(ir: &QueryIr) -> Option<StreamPlan> {
    let (ehr, root_tree) = match &ir.contains {
        ContainsTree::Operand { source, contained } => match ir.sources.get(source.0) {
            Some(Source::Ehr(_)) => match contained.as_deref() {
                Some(Contained {
                    link: Link::Contains,
                    tree,
                }) => (Some(source.0), tree),
                _ => return None,
            },
            Some(Source::Rm(_)) => (None, &ir.contains),
            Some(Source::Version(_)) | None => return None,
        },
        _ => return None,
    };
    let ContainsTree::Operand { source, contained } = root_tree else {
        return None;
    };
    let root = source.0;
    let Some(Source::Rm(r)) = ir.sources.get(root) else {
        return None;
    };
    if r.rm_type.is_empty() || !r.rm_type.names().iter().all(|t| is_vo_root_type(t)) {
        return None;
    }
    // A FOLDER root is ineligible: the streaming shape binds the root at
    // `num = 0`, but `EHR CONTAINS FOLDER` matches every folder node
    // (containment is transitive — QUERY master03 §Containment), which only
    // the flat shape's whole-table scan serves.
    if r.rm_type.names().iter().any(|t| t == "FOLDER") {
        return None;
    }
    let mut plan = StreamPlan {
        ehr,
        root,
        contained: Vec::new(),
    };
    if let Some(c) = contained.as_deref() {
        if !matches!(c.link, Link::Contains) {
            return None;
        }
        if !collect_contained(ir, &c.tree, root, &mut plan.contained) {
            return None;
        }
    }
    Some(plan)
}

/// Collect the contained content sources of a streaming chain (pre-order),
/// or `false` when the subtree is ineligible.
fn collect_contained(
    ir: &QueryIr,
    tree: &ContainsTree,
    parent: usize,
    out: &mut Vec<(usize, usize)>,
) -> bool {
    match tree {
        ContainsTree::And(a, b) => {
            collect_contained(ir, a, parent, out) && collect_contained(ir, b, parent, out)
        }
        ContainsTree::Or(..) => false,
        ContainsTree::Operand { source, contained } => {
            let sid = source.0;
            let Some(Source::Rm(r)) = ir.sources.get(sid) else {
                return false;
            };
            // A nested versioned-object root would open its own version
            // group — the flat shape owns that case.
            if r.rm_type.names().iter().any(|t| is_vo_root_type(t)) {
                return false;
            }
            out.push((sid, parent));
            match contained.as_deref() {
                None => true,
                Some(Contained {
                    link: Link::Contains,
                    tree,
                }) => collect_contained(ir, tree, sid, out),
                Some(_) => false,
            }
        }
    }
}

/// Whether an identified path must read the streaming ROOT source's node row.
/// The one root-sourced shape the version spine serves without the node row is
/// the direct `uid/value` synthesis (`version_uid_expr`: no structure hop, no
/// predicates — the `OBJECT_VERSION_ID` is composed from `version` columns per
/// RM common master06 §Version Identification). Everything else — promoted
/// columns, fragment reads, whole-object projection (empty fragment), any
/// predicate along the path — reads `node`. The bare-`uid` object projection is
/// conservatively counted as needing the node row (its non-projection uses fall
/// through to the fragment).
fn leaf_needs_root_node(leaf: &LeafPath, root: usize) -> bool {
    if leaf.source.0 != root {
        return false;
    }
    if leaf.anchor.is_empty()
        && leaf.root_predicate.is_none()
        && leaf.fragment.iter().all(|s| s.predicate.is_none())
    {
        let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
        if names.as_slice() == ["uid", "value"] {
            return false;
        }
    }
    true
}

fn path_needs_root_node(target: &PathTarget, root: usize) -> bool {
    match target {
        PathTarget::Data(leaf) => leaf_needs_root_node(leaf, root),
        // Version metadata reads `version`; EHR fields read `ehr`; an
        // `e/ehr_status/...` path joins its OWN EHR_STATUS root node (its
        // leaf is rooted at the EHR source, never the streaming root).
        PathTarget::Version { .. }
        | PathTarget::Ehr { .. }
        | PathTarget::EhrStatus(_)
        | PathTarget::Attestations { .. } => false,
    }
}

/// Whether `target` is the whole streaming root object itself (`c` in
/// `COUNT(c)`): no structure hop, no fragment, no predicate.
pub(super) fn is_whole_root_object(target: &PathTarget, root: usize) -> bool {
    matches!(target, PathTarget::Data(leaf)
        if leaf.source.0 == root
            && leaf.anchor.is_empty()
            && leaf.root_predicate.is_none()
            && leaf.is_whole_object())
}

/// Whether ANY identified path in the query (SELECT, WHERE, ORDER BY) reads
/// the streaming root's node row — the projection/predicate half of the
/// dead-root-lateral test (`build_from_streaming`).
///
/// A plain `COUNT` of the whole root object reads no node: it asks only
/// whether the object is there (QUERY master03 §COUNT), which the spine row
/// of a version that is not logically deleted already answers.
fn root_node_referenced(ir: &QueryIr, root: usize) -> bool {
    let mut needed = false;
    for column in &ir.select {
        match &column.value {
            SelectValue::Aggregate {
                func: AggFunc::Count,
                arg: Some(target),
                distinct: false,
            } if is_whole_root_object(target, root) => {}
            value => value.for_each_path(&mut |t| needed |= path_needs_root_node(t, root)),
        }
    }
    if let Some(filter) = &ir.filter {
        filter.for_each_path(&mut |t| needed |= path_needs_root_node(t, root));
    }
    for key in &ir.order_by {
        needed |= path_needs_root_node(&key.path, root);
    }
    needed
}

/// Whether the LIMIT-streaming FROM shape may apply to a population query.
/// QUERY master03 §LIMIT: without `ORDER BY`, "deterministic behavior" is
/// explicitly not required — which rows return is unconstrained, so a lazy
/// streaming scan is conformant. With `ORDER BY`, `DISTINCT`, or aggregates
/// the full row set is needed anyway, and a population query keeps the flat
/// shape for it. A population query that only counts its root objects takes
/// the streaming shape for its version spine
/// ([`StreamPlan::counts_roots`]).
pub(super) fn streaming_eligible(ir: &QueryIr, ctx: &SqlCtx) -> bool {
    ctx.limit.is_some()
        && ctx.ehr_ids.is_empty()
        && ir.order_by.is_empty()
        && !ir.distinct
        && !ir
            .select
            .iter()
            .any(|c| matches!(c.value, SelectValue::Aggregate { .. }))
}

impl Builder<'_> {
    /// Emits the streaming FROM shape for a LIMIT-bearing, unordered query: the
    /// version spine is the single FROM item and every node source a `LATERAL`
    /// under the `OFFSET 0` fence, so PostgreSQL stops at the LIMIT.
    ///
    /// It answers what the flat shape answers: each `LATERAL` returns all
    /// matching nodes (QUERY master03 §DISTINCT), a logically deleted version
    /// contributes no row ([`Self::stream_root`]), and without `ORDER BY` the rows
    /// returned are unspecified (QUERY master03 §LIMIT). No openEHR spec governs
    /// the join mechanics: our own design.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] when the plan names a source of the wrong
    /// kind (a planner defect), plus the per-source condition lowerings.
    pub(super) fn build_from_streaming(&mut self, plan: &StreamPlan) -> Result<(), AqlError> {
        self.streaming = true;
        let Some(Source::Rm(root)) = self.ir.sources.get(plan.root).cloned() else {
            return Err(SqlError::Unsupported(
                "streaming plan root is not an RM source".to_owned(),
            )
            .into());
        };

        // The version spine: the one FROM item everything joins onto.
        let v = format!("v{}", plan.root);
        self.vo_alias.insert(plan.root, v.clone());
        let anchors = self.value_anchors()?;
        let entry = if anchors.is_empty() {
            self.entry(plan, &v)?
        } else {
            None
        };
        let entry = self.stream_spine(&v, &root.scope, anchors, entry);
        self.q.and_where(hot(&v, VersionRow::Tier));
        let kinds: Vec<String> = root.rm_type.names().to_vec();
        self.q.and_where(col(&v, VersionRow::Kind).is_in(kinds));
        self.push_scope(&v, &root.scope)?;
        // The `ehr_ids` scope also binds the spine itself: on the root node
        // alone it would filter behind the lateral fence, after a walk of
        // every version in the store.
        if let Some(scoped) = self.ehr_ids_cond(&col(&v, VersionRow::EhrId)) {
            self.q.and_where(scoped);
        }

        if let Some(esid) = plan.ehr {
            let e = format!("e{esid}");
            self.join_ehr(&e, &v);
            let Some(Source::Ehr(src)) = self.ir.sources.get(esid).cloned() else {
                return Err(SqlError::Unsupported(
                    "streaming plan EHR is not an EHR source".to_owned(),
                )
                .into());
            };
            for p in &src.predicates {
                self.push_ehr_predicate(&e, p)?;
            }
            self.ehr_alias.insert(esid, e);
        }

        let group_root = self.stream_root(plan, &root, &v)?;
        self.group_roots.push(group_root.clone());
        self.group_vos.push(v.clone());
        if let Some(esid) = plan.ehr {
            self.roots_linked_to_ehr
                .insert(group_root, format!("e{esid}"));
        }

        // Contained content sources: one LATERAL per source, interval-bound
        // into its parent's subtree. A first-level source under a dead root
        // (no node alias) binds directly on the spine's version instead.
        for (sid, parent) in &plan.contained {
            let parent_alias = self.node_alias.get(parent).cloned();
            if parent_alias.is_none() && *parent != plan.root {
                return Err(SqlError::Unsupported(
                    "streaming plan parent without an alias".to_owned(),
                )
                .into());
            }
            let Some(Source::Rm(r)) = self.ir.sources.get(*sid).cloned() else {
                return Err(SqlError::Unsupported(
                    "streaming plan content is not an RM source".to_owned(),
                )
                .into());
            };
            if let Some(rows) = entry.as_ref().and_then(|entry| entry.rows_of(*sid)) {
                self.bind_entry_rows(*sid, &r, rows.to_owned(), parent_alias.as_deref())?;
                continue;
            }
            let alias = format!("n{sid}");
            let inner = format!("{alias}_s");
            let mut sub = Query::select();
            sub.column((Alias::new(inner.as_str()), Asterisk))
                .from_as(Node::Table, Alias::new(inner.as_str()))
                .offset(0);
            sub.and_where(hot(&inner, Node::Tier));
            if let Some(bound) = entry.as_ref().and_then(|entry| entry.bound(*sid, &inner)) {
                sub.and_where(bound);
            }
            if let Some(p) = &parent_alias {
                sub.and_where(strict_descendant(&inner, p));
            } else {
                // Dead-root binding: the root's subtree is the whole
                // versioned object, so strict containment in it is version
                // membership minus the root row itself (`num = 0`).
                sub.and_where(col(&inner, Node::VoId).eq(col(&v, VersionRow::VoId)))
                    .and_where(col(&inner, Node::SysVersion).eq(node_key(&v, &root.scope)))
                    .and_where(col(&inner, Node::Num).gt(0));
            }
            self.q.join_lateral(
                JoinType::Join,
                sub,
                Alias::new(alias.as_str()),
                Expr::val(true),
            );
            for cond in self.rm_conds(&alias, &r)? {
                self.q.and_where(cond);
            }
            self.node_alias.insert(*sid, alias);
        }
        Ok(())
    }

    /// Binds the contained source `sid` to `rows`, the entry's item that holds
    /// its rows of the spine's version, inside `parent`'s subtree or, under a
    /// dead root, anywhere below the root.
    ///
    /// # Errors
    /// [`AqlError`] from the source's condition lowerings.
    fn bind_entry_rows(
        &mut self,
        sid: usize,
        source: &RmSource,
        rows: String,
        parent: Option<&str>,
    ) -> Result<(), AqlError> {
        match parent {
            Some(p) => self.q.and_where(strict_descendant(&rows, p)),
            None => self.q.and_where(col(&rows, Node::Num).gt(0)),
        };
        for cond in self.rm_conds(&rows, source)? {
            self.q.and_where(cond);
        }
        self.node_alias.insert(sid, rows);
        Ok(())
    }

    /// Emits the version spine `v`, the one FROM item everything joins onto,
    /// behind `anchors`, the value anchors of the WHERE clause
    /// ([`Builder::value_anchors`]), or behind the item of `entry`
    /// ([`Builder::entry`]), which it returns: an anchor leads the chain, so
    /// the spine is probed by the anchor's versions even when the chain is too
    /// long for the planner to reorder it.
    ///
    /// Under `LATEST_VERSION` the leading anchor joins the head row on its
    /// content key and the head names the one version row, so an anchor row a
    /// chain of identical versions shares reaches one version (#4944).
    fn stream_spine(
        &mut self,
        v: &str,
        scope: &VersionScope,
        mut anchors: Vec<ValueAnchor>,
        entry: Option<(Entry, ValueAnchor)>,
    ) -> Option<Entry> {
        let entry = entry.map(|(entry, anchor)| {
            anchors.push(anchor);
            entry
        });
        let mut anchors = anchors.into_iter();
        match anchors.next() {
            Some(first) if matches!(scope, VersionScope::Latest) && first.version == v => {
                let h = head_alias(v);
                let head_link = col(&first.alias, Node::VoId).eq(col(&h, VoHead::VoId)).and(
                    col(&first.alias, Node::SysVersion).eq(col(&h, VoHead::TrunkHeadContentKey)),
                );
                self.q
                    .from_subquery(first.select, Alias::new(first.alias.as_str()));
                self.q.join_as(
                    JoinType::Join,
                    VoHead::Table,
                    Alias::new(h.as_str()),
                    head_link,
                );
                if entry.as_ref().is_some_and(Entry::named) {
                    // NOTE: our own design (#7553), a named EHR's version is probed by its key behind a
                    // fence, so the plan holds whatever the statistics say (#4487).
                    let mut version = Query::select();
                    version
                        .column(Asterisk)
                        .from(VersionRow::Table)
                        .and_where(hot_unaliased())
                        .and_where(Expr::col(VersionRow::VoId).eq(col(&h, VoHead::VoId)))
                        .and_where(
                            Expr::col(VersionRow::SysVersion)
                                .eq(col(&h, VoHead::TrunkHeadSysVersion)),
                        )
                        .offset(0);
                    self.q
                        .join_lateral(JoinType::Join, version, Alias::new(v), Expr::val(true));
                } else {
                    let version_link = col(v, VersionRow::VoId).eq(col(&h, VoHead::VoId)).and(
                        col(v, VersionRow::SysVersion).eq(col(&h, VoHead::TrunkHeadSysVersion)),
                    );
                    self.q.join_as(
                        JoinType::Join,
                        VersionRow::Table,
                        Alias::new(v),
                        version_link,
                    );
                }
                self.joined_heads.insert(h);
            }
            Some(first) => {
                let link = first.link();
                self.q
                    .from_subquery(first.select, Alias::new(first.alias.as_str()));
                self.q
                    .join_as(JoinType::Join, VersionRow::Table, Alias::new(v), link);
            }
            None => match self.named_table(VersionRow::Table, VersionRow::EhrId, true, None) {
                Some(rows) => {
                    self.q.from_as(Alias::new(rows.as_str()), Alias::new(v));
                    self.named.spine = true;
                }
                None => {
                    self.q.from_as(VersionRow::Table, Alias::new(v));
                }
            },
        }
        for anchor in anchors {
            let link = anchor.link();
            self.q.join_subquery(
                JoinType::Join,
                anchor.select,
                Alias::new(anchor.alias.as_str()),
                link,
            );
        }
        entry
    }

    /// Emits the streaming root's node lateral, or elides it, and returns the
    /// node alias, or the spine, which carries `ehr_id`, when elided.
    ///
    /// The lateral is elided when the root carries no condition beyond its RM
    /// type and no path reads its node row ([`root_node_referenced`]). Only a
    /// logically deleted version has no root node (RM common master06 §Logical
    /// Deletion), so the elided shape filters on `lifecycle_state <> '523'`. No
    /// openEHR spec governs the join mechanics: our own design.
    ///
    /// # Errors
    /// [`AqlError`] from the root's condition lowerings.
    fn stream_root(
        &mut self,
        plan: &StreamPlan,
        root: &RmSource,
        v: &str,
    ) -> Result<String, AqlError> {
        let root_node_needed = root.archetype.is_some()
            || root.name.is_some()
            || !root.standard.is_empty()
            || root_node_referenced(self.ir, plan.root);
        if !root_node_needed {
            self.q.and_where(
                col(v, VersionRow::LifecycleState)
                    .ne(Expr::val(crate::versioning::lifecycle::state::DELETED)),
            );
            return Ok(v.to_owned());
        }
        let root_alias = format!("n{}", plan.root);
        let named = if self.named.spine {
            self.named_table(Node::Table, Node::EhrId, true, Some(&root.rm_type))
        } else {
            None
        };
        if let Some(rows) = named {
            let link = col(&root_alias, Node::VoId)
                .eq(col(v, VersionRow::VoId))
                .and(col(&root_alias, Node::SysVersion).eq(node_key(v, &root.scope)));
            self.q.join_as(
                JoinType::Join,
                Alias::new(rows.as_str()),
                Alias::new(root_alias.as_str()),
                link,
            );
            self.node_alias.insert(plan.root, root_alias.clone());
            for cond in self.rm_conds(&root_alias, root)? {
                self.q.and_where(cond);
            }
            return Ok(root_alias);
        }
        let mut sub = Query::select();
        sub.column(Asterisk)
            .from(Node::Table)
            .and_where(hot_unaliased())
            .and_where(Expr::col(Node::VoId).eq(col(v, VersionRow::VoId)))
            .and_where(Expr::col(Node::SysVersion).eq(node_key(v, &root.scope)))
            .and_where(Expr::col(Node::Num).eq(Expr::val(0)))
            .offset(0);
        self.q.join_lateral(
            JoinType::Join,
            sub,
            Alias::new(root_alias.as_str()),
            Expr::val(true),
        );
        self.node_alias.insert(plan.root, root_alias.clone());
        for cond in self.rm_conds(&root_alias, root)? {
            self.q.and_where(cond);
        }
        Ok(root_alias)
    }

    /// Joins the `ehr` row `e` of the spine's version `v`: the rows of the
    /// EHRs the statement names, read once ([`Builder::named_table`]), or the
    /// table.
    fn join_ehr(&mut self, e: &str, v: &str) {
        let link = col(e, Ehr::Id).eq(col(v, VersionRow::EhrId));
        match self.named_table(Ehr::Table, Ehr::Id, false, None) {
            Some(rows) => {
                self.q.join_as(
                    JoinType::Join,
                    Alias::new(rows.as_str()),
                    Alias::new(e),
                    link,
                );
            }
            None => {
                self.q
                    .join_as(JoinType::Join, Ehr::Table, Alias::new(e), link);
            }
        }
    }
}
