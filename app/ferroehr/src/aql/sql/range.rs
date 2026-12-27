// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry a range on a value gives a statement (`super::anchor`).
//!
//! A range index keys a row by its own `archetype_node_id`, and an at-code is
//! shared by every archetype. Beside a source that names no archetype the range
//! is an anchor alone. Beside one that does, a statement that reads every match
//! enters by the versions that hold both a row of the archetype and a row in
//! the range, each side read once from its index (`Builder::meeting`, #8473),
//! and any other statement by the archetype (#7554). No openEHR spec governs
//! access paths: our own design.

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait, Query, SelectStatement, UnionType};

use crate::aql::error::AqlError;
use crate::aql::ir::{self, LeafPath, PathTarget, QueryDomain};
use crate::db::iden::Node;

use super::Builder;
use super::anchor::{RangeEntry, Ranged, ValueAnchor, leaf_step};
use super::entry::ehr_type_indexed;
use super::expr::{binoper, col, hot, iden, type_cond};
use super::head::is_root_only;

/// The range comparisons of one leaf: what they read and what each keeps.
pub(super) struct Range<'a> {
    pub(super) leaf: &'a LeafPath,
    pub(super) ranged: Ranged,
    pub(super) bounds: Vec<Kept>,
}

/// The values one comparison keeps, lowered.
pub(super) enum Kept {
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
}

impl Builder<'_> {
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
            Ok(range.conds(node))
        })
    }

    /// The anchor of `ranges`, the ranges of one source that names an
    /// archetype on nodes that name none: the versions that hold a row of the
    /// archetype and a row in each range; `None` without a range or when the
    /// source has no version row.
    ///
    /// An `INTERSECT` reads each side once whatever the planner expects of it,
    /// the archetype's rows from the keys of `idx_node_hot_ehr_entry` alone
    /// (PostgreSQL 18, "Combining Queries"). A join would probe one side per
    /// row of the other where the statistics call both small, and they always
    /// call a range small: they hold the share of the at-code and the share of
    /// the values apart (#8473).
    ///
    /// # Errors
    /// [`AqlError`] from the type, archetype and step predicate lowerings.
    pub(super) fn meeting(
        &mut self,
        ranges: &[Range<'_>],
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some(leaf) = ranges.first().map(|range| range.leaf) else {
            return Ok(None);
        };
        let ir = self.ir;
        let (Some(ir::Source::Rm(source)), Some(version)) = (
            ir.sources.get(leaf.source.0),
            self.version_alias_of(leaf.source.0),
        ) else {
            return Ok(None);
        };
        let alias = format!("va{}", self.next_ctr());
        let holder = format!("{alias}_a");
        let versions = |select: &mut SelectStatement, node: &str| {
            select
                .column((iden(node), Node::VoId))
                .column((iden(node), Node::SysVersion));
        };
        let mut select = Query::select();
        versions(&mut select, &holder);
        select
            .from_as(Node::Table, iden(holder.as_str()))
            .and_where(hot(&holder, Node::Tier));
        if let Some(of_type) = type_cond(&holder, &source.rm_type)? {
            select.and_where(of_type);
        }
        if let Some(archetype) = &source.constraint.archetype {
            select.and_where(self.archetype_cond(&holder, archetype)?);
        }
        let node = format!("{alias}_n");
        for range in ranges {
            let predicate = leaf_step(ir, range.leaf).and_then(|(_, predicate)| predicate);
            let of = |_: &Self, node: &str| Ok(range.conds(node));
            let mut rows = self.anchor_rows(&node, predicate, &of, false)?;
            versions(&mut rows, &node);
            select.union(UnionType::Intersect, rows);
        }
        let key = self.node_key_of(&version);
        Ok(Some(ValueAnchor::new(alias, version, key, select)))
    }

    /// Whether a statement whose range on `leaf` stands beside the archetype of
    /// `leaf`'s source enters by both (`Builder::meeting`, #8473): it reads
    /// every match whatever its LIMIT, and nothing else could be its entry.
    ///
    /// An aggregate reads every match, and so does an ORDER BY on a path of the
    /// contained source, which no index orders. Any other statement may stop at
    /// its LIMIT, and would read both sides to their end first. A statement that
    /// names EHRs or a caseload, a version or an EHR predicate, or a WHERE
    /// clause on another source, may enter there and reads less. No openEHR spec
    /// governs access paths: our own design.
    pub(super) fn reads_every_match(&self, filter: &ir::Expr, leaf: &LeafPath) -> bool {
        let own = |target: &PathTarget| matches!(target, PathTarget::Data(other) if other.source == leaf.source);
        let ends_late =
            self.ir.aggregates() || self.ir.order_by.first().is_some_and(|key| own(&key.path));
        let mut alone = true;
        filter.for_each_path(&mut |target| alone &= own(target));
        ends_late
            && alone
            && self.range_entry == RangeEntry::Free
            && !self.streaming
            && self.ir.domain == QueryDomain::Clinical
            && self.ctx.ehr_ids.is_empty()
            && self.ctx.caseload.is_none()
            && self.ir.sources.iter().all(|source| match source {
                ir::Source::Ehr(ehr) => ehr.constraint == ir::EhrConstraint::default(),
                ir::Source::Rm(rm) => matches!(rm.scope, ir::VersionScope::Latest),
                ir::Source::Version(_) => false,
            })
            && matches!(
                self.ir.sources.get(leaf.source.0),
                Some(ir::Source::Rm(source))
                    if ehr_type_indexed(&source.rm_type) && !is_root_only(&source.rm_type)
            )
    }

    /// Whether a range on `leaf` alone is no entry: the source of `leaf` names
    /// an archetype and the node the range reads does not. The range indexes key
    /// a row by its own `archetype_node_id`, and an at-code such as `at0004` is
    /// shared by every archetype, so it keeps the rows of all of them (#7554). No openEHR spec
    /// governs access paths: our own design.
    pub(super) fn archetype_leads(&self, leaf: &LeafPath) -> bool {
        let names_archetype = |constraint: Option<&ir::ArchetypeConstraint>| {
            matches!(
                constraint,
                Some(ir::ArchetypeConstraint::Archetype(_) | ir::ArchetypeConstraint::Param(_))
            )
        };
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
}
