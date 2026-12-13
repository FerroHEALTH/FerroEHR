// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of a streaming statement through the content it contains (#7543,
//! #7554).
//!
//! A streaming statement reads the versions of the EHRs it names, and a source
//! its root contains is a `LATERAL` over the root's subtree: one probe of every
//! node of every version, of which few have the contained type. The entry reads
//! instead the node rows of those EHRs that have the type and archetype, through
//! `idx_node_hot_ehr_type`, one item row per row, and leads the spine with them:
//! the version of each row is reached by its key, and the contained source binds
//! that one row by its number. A version that holds no such row is never read.
//! The item stands behind an `OFFSET 0` fence, so it is read once: a generic
//! plan would otherwise probe it once for every version of the EHR.
//!
//! The item keeps every row the source binds, since it states the source's own
//! type and archetype conditions on the same rows, and adds none, since the
//! source keeps all of its own conditions. The archetype is read off each row
//! the index gives, never through an index of its own: over the store, an
//! archetype keeps the rows of every EHR (#4487).
//!
//! A clinical statement over the population that streams toward its LIMIT
//! reads the source's rows themselves: the item is those rows, unfenced, and the source
//! binds them with no `LATERAL` of its own. The planner then takes the rows of a
//! rare type first, by a skip scan of `idx_node_hot_ehr_type` or through
//! `idx_node_hot_arch_subsume`, and probes the rows of a common type from the
//! versions it walks (PostgreSQL 18, "Multicolumn Indexes"). No openEHR spec
//! governs access paths: our own design.

use sea_query::{Alias, Asterisk, Expr, ExprTrait as _, Query};

use crate::aql::error::AqlError;
use crate::aql::ir::{QueryDomain, RmSource, Source, TypeSet};
use crate::db::iden::{NODE_EHR_TYPE_UNINDEXED, Node};

use super::anchor::{RangeEntry, ValueAnchor};
use super::expr::{cast, col, hot, type_cond};
use super::stream::StreamPlan;
use super::{Builder, pinned_ehr};

/// The entry of a streaming statement: the contained source whose node rows
/// its item names, one item row per row.
#[derive(Debug)]
pub(super) struct Entry {
    /// The contained source.
    source: usize,
    /// The item's alias.
    alias: String,
    /// Whether the item holds the source's whole rows, which the source binds
    /// in place of a `LATERAL` of its own.
    rows: bool,
}

impl Entry {
    /// The bound of the contained source `sid`'s `LATERAL`, whose rows are
    /// `inner`, to the one node row the item names, when the item names that
    /// source's rows.
    pub(super) fn bound(&self, sid: usize, inner: &str) -> Option<Expr> {
        (self.source == sid && !self.rows)
            .then(|| col(inner, Node::Num).eq(col(&self.alias, Node::Num)))
    }

    /// The alias of the item when it holds the whole rows of the contained
    /// source `sid`.
    pub(super) fn rows_of(&self, sid: usize) -> Option<&str> {
        (self.source == sid && self.rows).then_some(self.alias.as_str())
    }
}

impl Builder<'_> {
    /// The entry of the streaming `plan` over the version alias `v`, or `None`
    /// when the statement neither names an EHR nor streams over the population,
    /// or contains no source the index serves.
    ///
    /// The source is the first contained one, in pre-order, that carries an
    /// archetype, or else the first with a type: every type it binds must be one
    /// the index holds, which the literal type condition proves in a generic
    /// plan (PostgreSQL 18, "Partial Indexes").
    ///
    /// # Errors
    /// [`AqlError`] from the source's type and archetype condition lowering.
    pub(super) fn entry(
        &mut self,
        plan: &StreamPlan,
        v: &str,
    ) -> Result<Option<(Entry, ValueAnchor)>, AqlError> {
        let indexed = |r: &RmSource| ehr_type_indexed(&r.rm_type);
        let candidates: Vec<(usize, RmSource)> = plan
            .contained()
            .iter()
            .filter_map(|(sid, _)| match self.ir.sources.get(*sid) {
                Some(Source::Rm(r)) if indexed(r) => Some((*sid, r.clone())),
                _ => None,
            })
            .collect();
        let Some((source, r)) = candidates
            .iter()
            .find(|(_, r)| r.archetype.is_some())
            .or_else(|| candidates.first())
            .cloned()
        else {
            return Ok(None);
        };
        let alias = format!("ea{}", self.next_ctr());
        let node = format!("{alias}_n");
        let owned = self.entry_ehrs(&node);
        let population = owned.is_none()
            && self.range_entry == RangeEntry::Leading
            && self.ir.domain == QueryDomain::Clinical;
        if owned.is_none() && !population {
            return Ok(None);
        }
        let mut select = Query::select();
        if population {
            select.column((Alias::new(node.as_str()), Asterisk));
        } else {
            select
                .column((Alias::new(node.as_str()), Node::VoId))
                .column((Alias::new(node.as_str()), Node::SysVersion))
                .column((Alias::new(node.as_str()), Node::Num))
                .offset(0);
        }
        select
            .from_as(Node::Table, Alias::new(node.as_str()))
            .and_where(hot(&node, Node::Tier));
        if let Some(owned) = owned {
            select.and_where(owned);
        }
        if let Some(cond) = type_cond(&node, &r.rm_type)? {
            select.and_where(cond);
        }
        if let Some(archetype) = &r.archetype {
            let cond = self.archetype_cond(&node, archetype)?;
            // NOTE: our own design (#7554), over the population the archetype is the entry's
            // own key (`idx_node_hot_arch_subsume`); within named EHRs it is read per row.
            select.and_where(if population {
                cond
            } else {
                Expr::cust_with_exprs("($1) IS TRUE", [cond])
            });
        }
        let key = self.node_key_of(v);
        Ok(Some((
            Entry {
                source,
                alias: alias.clone(),
                rows: population,
            },
            ValueAnchor::new(alias, v.to_owned(), key, select),
        )))
    }

    /// The condition that a row of `node` belongs to an EHR the statement
    /// names: the `ehr_ids` scope, or the one EHR its text pins, or `None`.
    fn entry_ehrs(&self, node: &str) -> Option<Expr> {
        let owner = || col(node, Node::EhrId);
        if let Some(scoped) = self.ehr_ids_cond(owner()) {
            return Some(scoped);
        }
        let pinned = pinned_ehr(self.ir, self.params)?;
        // NOTE: our own design (#7543), an id that is no UUID names no EHR, so the statement
        // answers nothing whatever its entry, and keeps its spine.
        let id = pinned.parse::<uuid::Uuid>().ok()?;
        Some(owner().eq(cast(Expr::val(id.to_string()), "uuid")))
    }
}

/// Whether `types` names rows `idx_node_hot_ehr_type` holds: at least one type,
/// and none the index leaves out.
pub(super) fn ehr_type_indexed(types: &TypeSet) -> bool {
    !types.is_empty()
        && types
            .names()
            .iter()
            .all(|t| !NODE_EHR_TYPE_UNINDEXED.contains(&t.as_str()))
}
