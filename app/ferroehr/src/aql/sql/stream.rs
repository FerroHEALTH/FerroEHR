// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The streaming FROM shape for a LIMIT-bearing, unordered query: the
//! eligible linear containment chain ([`streaming_plan`]) and its lowering
//! onto the version spine ([`Builder::build_from_streaming`]), with every
//! node source a `LATERAL` off that spine. No openEHR spec governs the join
//! mechanics: our own design.

use openehr_query::lexer::CompOp;
use sea_query::{Asterisk, Expr, ExprTrait as _, JoinType, Query};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{
    self, AggFunc, Coercion, Contained, ContainsTree, EhrField, LeafPath, Link, NodeConstraint,
    Operand, PathTarget, QueryIr, RmSource, SelectValue, Source, TypedLit, VersionScope,
};
use crate::db::iden::{Ehr, Node, VersionRow, VoHead};

use super::anchor::ValueAnchor;
use super::entry::Entry;
use super::expr::{col, hot, hot_unaliased, iden, type_cond};
use super::from::{ExistsAnchor, is_vo_root_type, referenced_sources, strict_descendant};
use super::head::{head_alias, node_key};
use super::late::Late;
use super::newest;
use super::value::version_template_leaf;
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
    /// The `OR` containments no path reads a variable of, each with the
    /// source id of its parent: a condition on the parent, binding no row.
    filters: Vec<(usize, ContainsTree)>,
}

impl StreamPlan {
    /// The contained content sources as `(source id, parent source id)`, in
    /// pre-order.
    pub(super) fn contained(&self) -> &[(usize, usize)] {
        &self.contained
    }

    /// The versioned-object root source.
    pub(super) const fn root(&self) -> usize {
        self.root
    }

    /// Whether the chain holds the root alone: no contained source and no
    /// `OR` containment.
    pub(super) fn bare(&self) -> bool {
        self.contained.is_empty() && self.filters.is_empty()
    }

    /// Whether a path of the population statement `ir` reads the root's node
    /// row ([`root_node_referenced`]).
    pub(super) fn reads_root(&self, ir: &QueryIr) -> bool {
        root_node_referenced(ir, self.root, true)
    }

    /// Whether the query only counts the root objects of this chain: every
    /// SELECT column is `COUNT(*)` or a plain `COUNT` of the whole root, and
    /// nothing is contained below the root. Such a count reads the version
    /// spine alone (QUERY master03 §COUNT), which the flat shape cannot
    /// skip.
    pub(super) fn counts_roots(&self, ir: &QueryIr) -> bool {
        self.contained.is_empty()
            && self.filters.is_empty()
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
            if src.constraint.predicates.iter().any(|p| p.field == EhrField::EhrId
                && p.op == CompOp::Eq
                && p.value.bind().is_some()));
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
        filters: Vec::new(),
    };
    if let Some(c) = contained.as_deref() {
        if !matches!(c.link, Link::Contains) {
            return None;
        }
        if !collect_contained(ir, &c.tree, root, &mut plan) {
            return None;
        }
    }
    Some(plan)
}

/// Collect the contained content sources of a streaming chain (pre-order),
/// or `false` when the subtree is ineligible.
///
/// An `OR` no path reads a variable of, all of whose operands are content
/// inside the parent's object, is a condition on the parent, an `EXISTS` of
/// its operands (QUERY master03 §Containment), so it keeps the chain (#7554).
fn collect_contained(
    ir: &QueryIr,
    tree: &ContainsTree,
    parent: usize,
    plan: &mut StreamPlan,
) -> bool {
    match tree {
        ContainsTree::And(a, b) => {
            collect_contained(ir, a, parent, plan) && collect_contained(ir, b, parent, plan)
        }
        ContainsTree::Or(..) => {
            let referenced = referenced_sources(ir);
            let mut sources = Vec::new();
            tree_sources(tree, &mut sources);
            let held = sources.iter().all(|sid| {
                !referenced.contains(sid)
                    && matches!(ir.sources.get(*sid), Some(Source::Rm(r))
                        if !r.rm_type.names().iter().any(|t| is_vo_root_type(t)))
            });
            if held {
                plan.filters.push((parent, tree.clone()));
            }
            held
        }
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
            plan.contained.push((sid, parent));
            match contained.as_deref() {
                None => true,
                Some(Contained {
                    link: Link::Contains,
                    tree,
                }) => collect_contained(ir, tree, sid, plan),
                Some(_) => false,
            }
        }
    }
}

/// Collects into `out` the id of every source of `tree`, nested containment
/// included.
fn tree_sources(tree: &ContainsTree, out: &mut Vec<usize>) {
    match tree {
        ContainsTree::And(a, b) | ContainsTree::Or(a, b) => {
            tree_sources(a, out);
            tree_sources(b, out);
        }
        ContainsTree::Operand { source, contained } => {
            out.push(source.0);
            if let Some(c) = contained.as_deref() {
                tree_sources(&c.tree, out);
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
/// of a version that is not logically deleted already answers. Over the
/// `population`, the whole root object reads its version's body
/// (`select::emit_version_object`) and a template id its version row
/// ([`filter_needs_root_node`]), so neither reads it (#7554).
fn root_node_referenced(ir: &QueryIr, root: usize, population: bool) -> bool {
    let mut needed = false;
    for column in &ir.select {
        match &column.value {
            SelectValue::Aggregate {
                func: AggFunc::Count,
                arg: Some(target),
                distinct: false,
            } if is_whole_root_object(target, root) => {}
            SelectValue::Path(target) if population && is_whole_root_object(target, root) => {}
            value => value.for_each_path(&mut |t| needed |= path_needs_root_node(t, root)),
        }
    }
    if let Some(filter) = &ir.filter {
        needed |= if population {
            filter_needs_root_node(ir, filter, root)
        } else {
            let mut read = false;
            filter.for_each_path(&mut |t| read |= path_needs_root_node(t, root));
            read
        };
    }
    for key in &ir.order_by {
        needed |= path_needs_root_node(&key.path, root);
    }
    needed
}

/// Whether the WHERE clause `filter` reads the streaming root's node row.
///
/// A text comparison of a `COMPOSITION` root's template id reads
/// `version.template_id` (`value::version_template_leaf`), so it reads no node
/// row (#7554); every other path is judged by [`path_needs_root_node`].
fn filter_needs_root_node(ir: &QueryIr, filter: &ir::Expr, root: usize) -> bool {
    let version_template = |operand: &Operand| match operand {
        Operand::Path(PathTarget::Data(leaf)) => version_template_leaf(ir, leaf),
        _ => false,
    };
    match filter {
        ir::Expr::And(a, b) | ir::Expr::Or(a, b) => {
            filter_needs_root_node(ir, a, root) || filter_needs_root_node(ir, b, root)
        }
        ir::Expr::Not(a) => filter_needs_root_node(ir, a, root),
        ir::Expr::Compare {
            lhs,
            rhs,
            coercion: Coercion::Text,
            ..
        } if version_template(lhs) || version_template(rhs) => [lhs, rhs]
            .into_iter()
            .filter(|operand| !version_template(operand))
            .any(|operand| match operand {
                Operand::Path(t) => path_needs_root_node(t, root),
                Operand::Literal(_) | Operand::Param(_) => false,
                Operand::Function { .. } => true,
            }),
        other => {
            let mut needed = false;
            other.for_each_path(&mut |t| needed |= path_needs_root_node(t, root));
            needed
        }
    }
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
        && !ir.aggregates()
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
        let entry = self.lead_spine(plan, &root, &v)?;
        if !self.named.spine {
            self.q.and_where(hot(&v, VersionRow::Tier));
        }
        let kinds: Vec<String> = root.rm_type.names().to_vec();
        self.q.and_where(col(&v, VersionRow::Kind).is_in(kinds));
        self.push_scope(&v, &root.scope, false)?;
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
            self.ehr_alias.insert(esid, e);
            for cond in self.ehr_conds(src.id, &src.constraint)? {
                self.q.and_where(cond);
            }
        }

        let group_root = self.stream_root(plan, &root, &v, entry.as_ref())?;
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
            let subtree = entry
                .as_ref()
                .and_then(|entry| entry.subtree_of(*sid))
                .map(str::to_owned)
                .map(|item| self.subtree(&item));
            let mut sub = Query::select();
            sub.column((iden(inner.as_str()), Asterisk)).offset(0);
            match &subtree {
                Some(rows) => sub.from_function(subtree_rows(rows), iden(inner.as_str())),
                None => sub.from_as(Node::Table, iden(inner.as_str())),
            };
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
            self.q
                .join_lateral(JoinType::Join, sub, iden(alias.as_str()), Expr::val(true));
            for cond in self.rm_conds(&alias, &r)? {
                self.q.and_where(cond);
            }
            if let Some(rows) = subtree {
                self.named.subtrees.insert(alias.clone(), rows);
            }
            self.node_alias.insert(*sid, alias);
        }
        self.stream_filters(plan, &root, &v)
    }

    /// Emits the spine `v` of `plan` over the root `root` behind what leads it: the
    /// walk of the start times ([`newest`]), the value anchors, or the entry, which
    /// it returns.
    ///
    /// # Errors
    /// [`AqlError`] from the lowering of the anchors, the entry and the walk.
    fn lead_spine(
        &mut self,
        plan: &StreamPlan,
        root: &RmSource,
        v: &str,
    ) -> Result<Option<Entry>, AqlError> {
        self.newest = newest::walked(self.ir, self.ctx, plan);
        if let Some(order) = self.newest.clone() {
            self.walk_newest((&format!("n{}", plan.root), root), v, order)?;
            return Ok(None);
        }
        let anchors = self.value_anchors()?;
        let entry = if anchors.is_empty() {
            self.entry(plan, v)?
        } else {
            None
        };
        let (heads, late) = self.spine_reads(plan, root, v, &anchors, entry.as_ref());
        Ok(self.stream_spine(v, &root.scope, anchors, entry, heads, late))
    }

    /// Tests the `OR` containments of `plan` ([`StreamPlan::filters`]) on
    /// their parents: on a parent's node row, or below the root `root` of the
    /// spine `v` when the statement binds no root node row.
    ///
    /// # Errors
    /// [`AqlError`] from the edge classification and the condition lowerings.
    fn stream_filters(
        &mut self,
        plan: &StreamPlan,
        root: &RmSource,
        v: &str,
    ) -> Result<(), AqlError> {
        for (parent, tree) in &plan.filters {
            let anchor = match (self.node_alias.get(parent), self.ir.sources.get(*parent)) {
                (Some(alias), Some(Source::Rm(r))) => {
                    ExistsAnchor::Vo(alias.clone(), r.rm_type.clone())
                }
                _ => ExistsAnchor::Version(
                    v.to_owned(),
                    node_key(v, &root.scope),
                    root.rm_type.clone(),
                ),
            };
            let cond = match self.one_exists(&anchor, tree)? {
                Some(one) => one,
                None => self.contained_exists(&anchor, tree)?,
            };
            self.q.and_where(cond);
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
    /// chain of identical versions shares reaches one version (#4944). With
    /// neither, the spine reads the named EHRs' heads when `heads_alone` or
    /// `late` says so ([`Builder::spine_reads`]).
    fn stream_spine(
        &mut self,
        v: &str,
        scope: &VersionScope,
        mut anchors: Vec<ValueAnchor>,
        entry: Option<(Entry, ValueAnchor)>,
        heads_alone: bool,
        late: Option<Late>,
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
                    .from_subquery(first.select, iden(first.alias.as_str()));
                self.q
                    .join_as(JoinType::Join, VoHead::Table, iden(&h), head_link);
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
                        .join_lateral(JoinType::Join, version, iden(v), Expr::val(true));
                } else {
                    let version_link = col(v, VersionRow::VoId).eq(col(&h, VoHead::VoId)).and(
                        col(v, VersionRow::SysVersion).eq(col(&h, VoHead::TrunkHeadSysVersion)),
                    );
                    self.q
                        .join_as(JoinType::Join, VersionRow::Table, iden(v), version_link);
                }
                self.joined_heads.insert(h.into_owned());
            }
            Some(first) => {
                let link = first.link();
                self.q
                    .from_subquery(first.select, iden(first.alias.as_str()));
                self.q
                    .join_as(JoinType::Join, VersionRow::Table, iden(v), link);
            }
            None if (heads_alone || late.is_some()) && self.named_trunk_heads().is_some() => {
                if let Some(rows) = self.named.heads {
                    self.q.from_as(rows, iden(v));
                    self.named.spine = true;
                    self.named.late = late;
                }
            }
            None => match self.named_table(VersionRow::Table, VersionRow::EhrId, true, None) {
                Some(rows) => {
                    self.q.from_as(rows, iden(v));
                    self.named.spine = true;
                    self.named.versions = Some(rows);
                }
                None => {
                    self.q.from_as(VersionRow::Table, iden(v));
                }
            },
        }
        for anchor in anchors {
            let link = anchor.link();
            self.q.join_subquery(
                JoinType::Join,
                anchor.select,
                iden(anchor.alias.as_str()),
                link,
            );
        }
        entry
    }

    /// Whether the statement reads nothing of its root's version row but what
    /// the latest version's row holds: it only counts its `LATEST_VERSION` root
    /// objects ([`StreamPlan::counts_roots`]), with no condition on the root
    /// and no WHERE clause, so the spine reads the named EHRs' heads alone
    /// ([`Builder::named_trunk_heads`], #7707).
    pub(super) fn reads_heads_alone(&self, plan: &StreamPlan, root: &RmSource) -> bool {
        matches!(root.scope, VersionScope::Latest)
            && plan.counts_roots(self.ir)
            && self.ir.filter.is_none()
            && root.constraint == NodeConstraint::default()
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
        entry: Option<&Entry>,
    ) -> Result<String, AqlError> {
        let root_node_needed = (root.constraint.archetype.is_some()
            && !entry.is_some_and(Entry::root))
            || root.constraint.asks_beyond_archetype()
            || root_node_referenced(self.ir, plan.root, !self.named.spine);
        if !root_node_needed {
            self.q.and_where(
                col(v, VersionRow::LifecycleState)
                    .ne(Expr::val(crate::versioning::lifecycle::state::DELETED)),
            );
            return Ok(v.to_owned());
        }
        let root_alias = format!("n{}", plan.root);
        if self.newest.is_some() {
            self.node_alias.insert(plan.root, root_alias.clone());
            for cond in self.source_conds(&root_alias, root)? {
                self.q.and_where(cond);
            }
            return Ok(root_alias);
        }
        let named = if self.named.spine {
            self.named_table(Node::Table, Node::EhrId, true, Some(&root.rm_type))
        } else {
            None
        };
        if let Some(rows) = named {
            self.named.roots.get_or_insert(rows);
            self.named.root_alias = Some(root_alias.clone());
            let link = col(&root_alias, Node::VoId)
                .eq(col(v, VersionRow::VoId))
                .and(col(&root_alias, Node::SysVersion).eq(node_key(v, &root.scope)));
            self.q
                .join_as(JoinType::Join, rows, iden(root_alias.as_str()), link);
            self.node_alias.insert(plan.root, root_alias.clone());
            let of_type = type_cond(&root_alias, &root.rm_type)?;
            for cond in self.rm_conds(&root_alias, root)? {
                if of_type.as_ref() != Some(&cond) {
                    self.q.and_where(cond);
                }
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
            iden(root_alias.as_str()),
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
        if self.newest.is_some() {
            self.join_walked_ehr(e, v);
            return;
        }
        let link = col(e, Ehr::Id).eq(col(v, VersionRow::EhrId));
        match self.named_table(Ehr::Table, Ehr::Id, false, None) {
            Some(rows) => {
                let pinned = self.named.spine && self.ctx.ehr_ids.is_empty();
                let link = if pinned { Expr::val(true) } else { link };
                self.q.join_as(JoinType::Join, rows, iden(e), link);
            }
            None => {
                self.q.join_as(JoinType::Join, Ehr::Table, iden(e), link);
            }
        }
    }
}

/// The node rows of the subtree array `rows` ([`Builder::subtree`]), as a
/// function a FROM item reads.
pub(super) fn subtree_rows(rows: &str) -> sea_query::FunctionCall {
    sea_query::Func::cust(iden("unnest")).arg(col(rows, iden(super::entry::SUBTREE_ROWS)))
}
