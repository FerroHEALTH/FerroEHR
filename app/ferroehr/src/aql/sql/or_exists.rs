// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One `EXISTS` for an `OR` of contained classes a streaming statement
//! tests on its chain (#7554).
//!
//! An `OR` of containment operands holds when a node row inside the anchor
//! binds one of them (QUERY master03 §Containment), so when every operand is a
//! class with no containment of its own, inside the same subtree, the test is
//! one `EXISTS` of a node row that satisfies the conditions of one operand or
//! another. The subtree is then read once, where an `EXISTS` per operand reads
//! it again for each operand the earlier ones miss. No openEHR spec governs
//! the join mechanics: our own design.

use sea_query::{Expr, ExprTrait as _, Query};

use crate::aql::error::AqlError;
use crate::aql::ir::{ContainsTree, RmSource, Source};
use crate::db::iden::Node;

use super::Builder;
use super::expr::{hot, iden};
use super::from::{EdgeKind, ExistsAnchor, classify_edge};

impl Builder<'_> {
    /// The one `EXISTS` of the `OR` `tree` inside `anchor`, or `None` when an
    /// operand has a containment of its own, is no RM class or is not a node
    /// of the anchor's subtree, or the anchor is an EHR.
    ///
    /// # Errors
    /// [`AqlError`] from the edge classification and the condition lowerings.
    pub(super) fn one_exists(
        &mut self,
        anchor: &ExistsAnchor,
        tree: &ContainsTree,
    ) -> Result<Option<Expr>, AqlError> {
        let types = match anchor {
            ExistsAnchor::Vo(_, types) | ExistsAnchor::Version(_, _, types) => types,
            ExistsAnchor::Ehr(_) | ExistsAnchor::Content(_) => return Ok(None),
        };
        let mut operands = Vec::new();
        if !self.plain_operands(tree, &mut operands) {
            return Ok(None);
        }
        for r in &operands {
            if classify_edge(types, &r.rm_type)? != EdgeKind::Structural {
                return Ok(None);
            }
        }
        let Some(first) = operands.first() else {
            return Ok(None);
        };
        let alias = format!("x{}", self.next_ctr());
        let mut sub = Query::select();
        sub.expr(Expr::val(1))
            .from_as(Node::Table, iden(alias.as_str()))
            .and_where(hot(&alias, Node::Tier));
        self.anchor_correlation(&mut sub, anchor, &alias, &first.rm_type, &first.scope)?;
        let mut any: Option<Expr> = None;
        for r in &operands {
            let one = self
                .rm_conds(&alias, r)?
                .into_iter()
                .reduce(sea_query::ExprTrait::and)
                .unwrap_or_else(|| Expr::val(true));
            any = Some(match any {
                Some(earlier) => earlier.or(one),
                None => one,
            });
        }
        if let Some(any) = any {
            sub.and_where(any);
        }
        Ok(Some(Expr::exists(sub)))
    }

    /// Collects into `out` the RM sources of the `OR` operands of `tree`, and
    /// whether each operand is a class with no containment of its own.
    fn plain_operands(&self, tree: &ContainsTree, out: &mut Vec<RmSource>) -> bool {
        match tree {
            ContainsTree::Or(a, b) => self.plain_operands(a, out) && self.plain_operands(b, out),
            ContainsTree::Operand {
                source,
                contained: None,
            } => match self.ir.sources.get(source.0) {
                Some(Source::Rm(r)) => {
                    out.push(r.clone());
                    true
                }
                _ => false,
            },
            ContainsTree::And(..) | ContainsTree::Operand { .. } => false,
        }
    }
}
