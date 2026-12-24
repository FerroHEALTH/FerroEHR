// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `MIN` and `MAX` over a date/time whose instant a `node` column holds: the
//! aggregate finds the row by the column, and the answer is the text stored
//! in that one row, since the input type "will also determine the return
//! type" (QUERY master03 §MIN, §MAX).
//!
//! The aggregate reads the instant and the row's key alone, both columns of
//! `idx_node_hot_ehr_entry`, so the first and the last contact of a patient or
//! a population read one fragment each. No openEHR spec governs the lowering:
//! our own design.

use sea_query::{CaseStatement, Expr, ExprTrait as _, Func};

use crate::aql::error::AqlError;
use crate::aql::ir::{AggFunc, Coercion, PathTarget, StructureStep};
use crate::db::iden::Node;

use super::coerce::written;
use super::expr::{cast, col, hot, iden};
use super::{Builder, ValueMode};

/// The alias prefix of the row an extreme's text is read from.
const HELD: &str = "held";

impl Builder<'_> {
    /// The stored text of the `func` extreme of `target`, or `None` when no
    /// column holds the instant of its one item a row.
    ///
    /// Two rows of one instant answer the row with the lower key for `MIN`
    /// and the higher one for `MAX`.
    ///
    /// # Errors
    /// [`AqlError`] from resolving the source node or lowering the read.
    pub(super) fn stored_extreme(
        &mut self,
        func: AggFunc,
        target: &PathTarget,
    ) -> Result<Option<Expr>, AqlError> {
        let PathTarget::Data(leaf) = target else {
            return Ok(None);
        };
        if leaf.root_predicate.is_some() || leaf.fragment_multi_valued() {
            return Ok(None);
        }
        let temporal = ValueMode::Value(Coercion::Temporal);
        let found: (String, &[StructureStep], Expr) =
            if let Some(instant) = self.promoted_leaf_expr(leaf, temporal) {
                (
                    self.source_node(leaf.source.0)?,
                    leaf.anchor.as_slice(),
                    instant,
                )
            } else {
                let (start, rest) = self.walk_start(leaf)?;
                match self.event_time_of(leaf, temporal) {
                    Some(column) if rest.is_empty() => {
                        let instant = col(&start, column);
                        (start, rest, instant)
                    }
                    _ => return Ok(None),
                }
            };
        let (row, rest, instant) = found;
        let key = [Node::VoId, Node::SysVersion, Node::Num];
        let [vo_id, sys_version, num] = key.map(|column| col(&row, column));
        let keyed = Expr::from(CaseStatement::new().case(
            instant.clone().is_not_null(),
            Expr::cust_with_exprs("ROW($1, $2, $3, $4)", [instant, vo_id, sys_version, num]),
        ));
        let extreme = Expr::from(match func {
            AggFunc::Min => Func::min(keyed),
            _ => Func::max(keyed),
        });

        let held = format!("{HELD}{}", self.next_ctr());
        let (mut read, steps) = self.anchored_walk(&held, rest)?;
        read.from_as(Node::Table, iden(held.as_str()));
        read.and_where(hot(&held, Node::Tier));
        for (column, field, ty) in [
            (Node::VoId, "to_jsonb($1) ->> 'f2'", "uuid"),
            (Node::SysVersion, "to_jsonb($1) ->> 'f3'", "int4"),
            (Node::Num, "to_jsonb($1) ->> 'f4'", "int4"),
        ] {
            let field = cast(Expr::cust_with_exprs(field, [extreme.clone()]), ty);
            read.and_where(col(&held, column).eq(field));
        }
        let at = steps.last().unwrap_or(&held);
        let (_, item) = self.item_at(leaf, ValueMode::Dated, at)?;
        read.expr(written(item));
        read.limit(1);
        Ok(Some(Expr::from(read)))
    }
}
