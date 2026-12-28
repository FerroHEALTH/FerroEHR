// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The walk the aggregates of one path share (#7554): when two or more
//! aggregates of the SELECT read one path in one mode, one `LATERAL`
//! aggregates each row's items once into their `MIN`, `MAX`, `SUM` and
//! `COUNT`, and each aggregate combines its column across the rows (QUERY
//! master03 §Aggregate functions). No openEHR spec governs the lowering: our
//! own design.

use sea_query::{Expr, Func};

use crate::aql::error::AqlError;
use crate::aql::ir::{AggFunc, Coercion, PathTarget, SelectValue};

use super::class::Key;
use super::expr::{always, iden};
use super::select::aggregate_mode;
use super::{Builder, ValueMode};

/// The column names of a shared walk's `LATERAL` ([`Builder::shared_walk`]).
const SHARED_MIN: &str = "min";
const SHARED_MAX: &str = "max";
const SHARED_SUM: &str = "sum";
const SHARED_COUNT: &str = "count";

/// One walk the aggregates of a statement share: the path, its mode and the
/// alias of the `LATERAL` that aggregates its items per row.
#[derive(Debug, Clone)]
pub(super) struct SharedWalk {
    target: PathTarget,
    mode: ValueMode,
    alias: String,
}

impl SharedWalk {
    /// The aggregate `func` across the rows of the per-row aggregates, as
    /// [`super::select::aggregate_over_items`] combines them.
    pub(super) fn aggregate(&self, func: AggFunc) -> Expr {
        let column = |name: &str| super::expr::derived_col(&self.alias, name);
        match func {
            AggFunc::Count => {
                Expr::cust_with_exprs("COALESCE(sum($1), 0)::int8", [column(SHARED_COUNT)])
            }
            AggFunc::Sum => Expr::from(Func::sum(column(SHARED_SUM))),
            AggFunc::Min => Expr::from(Func::min(column(SHARED_MIN))),
            AggFunc::Max => Expr::from(Func::max(column(SHARED_MAX))),
            AggFunc::Avg => Expr::cust_with_exprs(
                "sum($1) / NULLIF(sum($2), 0)",
                [column(SHARED_SUM), column(SHARED_COUNT)],
            ),
        }
    }
}

impl Builder<'_> {
    /// Whether two or more of the per-row aggregates the SELECT reads walk
    /// `target` under `mode`: an `AVG` reads its walk twice.
    pub(super) fn walk_shared(&self, target: &PathTarget, mode: ValueMode) -> bool {
        let reads: usize = self
            .ir
            .select
            .iter()
            .map(|column| match &column.value {
                SelectValue::Aggregate {
                    func,
                    arg: Some(arg),
                    distinct: false,
                } if *func != AggFunc::Count
                    && arg == target
                    && aggregate_mode(*func, arg) == mode =>
                {
                    if *func == AggFunc::Avg {
                        2
                    } else {
                        1
                    }
                }
                _ => 0,
            })
            .sum();
        reads > 1
    }

    /// The one `LATERAL` the aggregates over `target` under `mode` share,
    /// joined on first use, or `None` when the path is read without a walk.
    ///
    /// The `LATERAL` aggregates the row's items once into their `MIN`, `MAX`,
    /// `COUNT` and, for numbers, `SUM`, one row for every statement row, and each aggregate
    /// combines its column across the rows as [`super::select::aggregate_over_items`] does.
    ///
    /// # Errors
    /// [`AqlError`] from lowering the walk.
    pub(super) fn shared_walk(
        &mut self,
        target: &PathTarget,
        mode: ValueMode,
    ) -> Result<Option<SharedWalk>, AqlError> {
        if let Some(found) = self
            .shared_walks
            .iter()
            .find(|walk| walk.target == *target && walk.mode == mode)
        {
            return Ok(Some(found.clone()));
        }
        let Some(mut walk) = self.leaf_items(target, mode)? else {
            return Ok(None);
        };
        if let Some(filter) = self.where_filter_for(&walk)? {
            walk.sub.and_where(filter);
        }
        let alias = format!("ag{}", self.next_ctr());
        let mut sub = walk.sub;
        // Only numbers add: a text or a date/time has no sum (QUERY master03 §SUM).
        let sum = matches!(
            mode,
            ValueMode::Value(Coercion::Magnitude) | ValueMode::Raw(Key::Amount)
        )
        .then(|| (SHARED_SUM, Func::sum(walk.item.clone())));
        for (name, agg) in [
            (SHARED_MIN, Func::min(walk.item.clone())),
            (SHARED_MAX, Func::max(walk.item.clone())),
            (SHARED_COUNT, Func::count(walk.item.clone())),
        ]
        .into_iter()
        .chain(sum)
        {
            sub.expr_as(Expr::from(agg), iden(name));
        }
        if self.streaming {
            self.q.join_lateral(
                sea_query::JoinType::Join,
                sub,
                iden(alias.as_str()),
                always(),
            );
        } else {
            self.q.from_function(
                Func::cust(iden("LATERAL")).arg(Expr::from(sub)),
                iden(alias.as_str()),
            );
        }
        let shared = SharedWalk {
            target: target.clone(),
            mode,
            alias,
        };
        self.shared_walks.push(shared.clone());
        Ok(Some(shared))
    }
}
