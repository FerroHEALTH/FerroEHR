// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of a statement over named EHRs through the content it contains
//! (#7543).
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
//! archetype keeps the rows of every EHR (#4487). No openEHR spec governs access
//! paths: our own design.

use sea_query::{Alias, Expr, ExprTrait as _, Query};

use crate::aql::error::AqlError;
use crate::aql::ir::{RmSource, Source};
use crate::db::iden::{NODE_EHR_TYPE_UNINDEXED, Node};

use super::anchor::ValueAnchor;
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
}

impl Entry {
    /// The bound of the contained source `sid`'s `LATERAL`, whose rows are
    /// `inner`, to the one node row the item names, when the item names that
    /// source's rows.
    pub(super) fn bound(&self, sid: usize, inner: &str) -> Option<Expr> {
        (self.source == sid).then(|| col(inner, Node::Num).eq(col(&self.alias, Node::Num)))
    }
}

impl Builder<'_> {
    /// The entry of the streaming `plan` over the version alias `v`, or `None`
    /// when the statement names no EHR or contains no source the index serves.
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
        let indexed = |r: &RmSource| {
            !r.rm_type.is_empty()
                && r.rm_type
                    .names()
                    .iter()
                    .all(|t| !NODE_EHR_TYPE_UNINDEXED.contains(&t.as_str()))
        };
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
        let Some(owned) = self.entry_ehrs(&node) else {
            return Ok(None);
        };
        let mut select = Query::select();
        select
            .column((Alias::new(node.as_str()), Node::VoId))
            .column((Alias::new(node.as_str()), Node::SysVersion))
            .column((Alias::new(node.as_str()), Node::Num))
            .from_as(Node::Table, Alias::new(node.as_str()))
            .and_where(hot(&node, Node::Tier))
            .and_where(owned)
            .offset(0);
        if let Some(cond) = type_cond(&node, &r.rm_type)? {
            select.and_where(cond);
        }
        if let Some(archetype) = &r.archetype {
            let cond = self.archetype_cond(&node, archetype)?;
            select.and_where(Expr::cust_with_exprs("($1) IS TRUE", [cond]));
        }
        let key = self.node_key_of(v);
        Ok(Some((
            Entry {
                source,
                alias: alias.clone(),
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
