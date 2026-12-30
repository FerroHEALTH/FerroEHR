// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which statements take the streaming shape of [`super::stream`]. No openEHR
//! spec governs the SQL build: our own design.

use super::stream::{StreamPlan, streaming_plan};
use super::{SqlCtx, newest};
use crate::aql::ir::QueryIr;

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

/// The chain a statement of `ir` streams over; `None` for the flat shape. One
/// that names its EHRs enters by them and streams whatever its clauses (#5076).
pub(super) fn statement_plan(ir: &QueryIr, ctx: &SqlCtx) -> Option<StreamPlan> {
    streaming_plan(ir).filter(|plan| {
        streaming_eligible(ir, ctx)
            || ctx.names_ehrs()
            || (ctx.ehr_ids.is_empty() && (plan.counts_roots(ir) || plan.pins_one_ehr(ir)))
            || newest::walked(ir, ctx, plan)
    })
}
