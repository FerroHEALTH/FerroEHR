// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ORIGINAL_VERSION.attestations` (RM common master06 §Attestation): the reads
//! of a `v/attestations[...]/...` path off the `vo_attestation` rows of the
//! version row `v` binds.
//!
//! Each read is a correlated subquery over the attestations of that one
//! version, at committal and after it, as the version read serves them. The
//! predicate on `attestations` is a condition on the stored canonical
//! `ATTESTATION` ([`super::jsonpath`]) and the residual path a jsonpath into it, every
//! compared value bound in the `vars` jsonb. The rows carry `tier = 'hot'` as a
//! literal, so the cold partition is pruned at plan time, and the
//! `(vo_id, sys_version)` probe is the one `idx_vo_attestation_hot_version`
//! serves. No openEHR spec governs the storage or the lowering: our own
//! design.

use sea_query::{Expr, ExprTrait as _, Order, Query};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::LeafPath;
use crate::db::iden::{VersionRow, VoAttestation};

use super::class::Stored;
use super::coerce::coerce_value;
use super::elements::filtered;
use super::expr::{col, derived_col, hot, iden};
use super::value::{ItemWalk, fragment_items};
use super::{Builder, ValueMode};

impl Builder<'_> {
    /// The walk over every attestation of the version `leaf` is rooted at
    /// that satisfies its predicate, with the value `leaf` reads off one of
    /// them, and the alias of the attestation row.
    ///
    /// # Errors
    /// [`AqlError`] when the VERSION variable is bound to no version row, a
    /// parameter is unbound, or a compared value is no scalar.
    pub(super) fn attestation_walk(
        &mut self,
        leaf: &LeafPath,
        mode: ValueMode,
    ) -> Result<(ItemWalk, String), AqlError> {
        let voa = self
            .version_vo
            .get(&leaf.source.0)
            .cloned()
            .ok_or_else(|| {
                SqlError::Unsupported("an attestation path without a bound version".to_owned())
            })?;
        // No attribute of an ATTESTATION is a data value of any type (RM common §ATTESTATION).
        if leaf.dated {
            return Err(SqlError::Unsupported(
                "a value of any type below an attestation".to_owned(),
            )
            .into());
        }
        let alias = format!("x{}", self.next_ctr());
        let mut sub = Query::select();
        sub.from_as(VoAttestation::Table, iden(alias.as_str()));
        sub.and_where(hot(&alias, VoAttestation::Tier));
        sub.and_where(col(&alias, VoAttestation::VoId).eq(col(&voa, VersionRow::VoId)));
        sub.and_where(col(&alias, VoAttestation::SysVersion).eq(col(&voa, VersionRow::SysVersion)));
        let data = col(&alias, VoAttestation::Data);
        if let Some(pred) = &leaf.root_predicate {
            for cond in self.object_conds(&data, pred)? {
                sub.and_where(cond);
            }
        }
        let base = if leaf.fragment_multi_valued() && leaf.fragment.iter().all(filtered) {
            let (jp, vars) = self.fragment_path(leaf)?.unzip();
            let jp = jp.unwrap_or_else(|| "$".to_owned());
            fragment_items(&mut sub, data, &jp, vars.flatten(), self.next_ctr())
        } else {
            let mut reached = data;
            let mut steps = leaf.fragment.as_slice();
            while let Some(at) = steps.iter().position(|step| step.multi_valued) {
                let (upto, below) = steps.split_at(at + 1);
                let element = format!("f{}", self.next_ctr());
                self.open_items(&mut sub, reached, upto, &element)?;
                reached = derived_col(&element, &element);
                steps = below;
            }
            self.first_item(reached, steps)?
        };
        let walk = ItemWalk {
            sub,
            item: coerce_value(Stored::whole(base), mode, leaf.types.names()),
            bindings: Vec::new(),
        };
        Ok((walk, alias))
    }

    /// The value an attestation path reads in one row.
    ///
    /// Without `last`, a projection reads every matching attestation as ONE
    /// jsonb array cell, `NULL` when there is none
    /// (`ORIGINAL_VERSION.Attestations_valid` admits no empty list), and a
    /// scalar context (ORDER BY, a function argument, a comparison with
    /// another path) reads the first. With `last` (the `LAST(...)`
    /// extension) every context reads the path off the most recent matching
    /// attestation, `NULL` where that one lacks it.
    ///
    /// The order is the one the version read lists them in: those on the
    /// version at committal first, then by commit instant.
    ///
    /// # Errors
    /// [`AqlError`] from [`Self::attestation_walk`].
    pub(super) fn attestation_value(
        &mut self,
        leaf: &LeafPath,
        last: bool,
        mode: ValueMode,
    ) -> Result<Expr, AqlError> {
        let (walk, alias) = self.attestation_walk(leaf, mode)?;
        let mut sub = walk.sub;
        let at_committal = col(&alias, VoAttestation::AtCommittal);
        let time_committed = col(&alias, VoAttestation::TimeCommitted);
        let id = col(&alias, VoAttestation::Id);
        if last {
            sub.expr(walk.item);
            sub.order_by_expr(at_committal, Order::Asc);
            sub.order_by_expr(time_committed, Order::Desc);
            sub.order_by_expr(id, Order::Desc);
            sub.limit(1);
            return Ok(Expr::from(sub));
        }
        sub.and_where(walk.item.clone().is_not_null());
        // NOTE: QUERY master03 §Identified Paths is silent on projecting a
        // list-valued path; as for a list inside a node, every match is ONE cell.
        if matches!(mode, ValueMode::Projection) {
            sub.expr(Expr::cust_with_exprs(
                "jsonb_agg($1 ORDER BY $2 DESC, $3, $4)",
                [walk.item, at_committal, time_committed, id],
            ));
        } else {
            sub.expr(walk.item);
            sub.order_by_expr(at_committal, Order::Desc);
            sub.order_by_expr(time_committed, Order::Asc);
            sub.order_by_expr(id, Order::Asc);
            sub.limit(1);
        }
        Ok(Expr::from(sub))
    }
}
