// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one EHR a query names, read off its containment tree and its filter.

use openehr_query::lexer::CompOp;

use crate::aql::ir::{
    self, Bind, ContainsTree, EhrField, Operand, ParamValue, Params, PathTarget, QueryIr, Source,
    TypedLit,
};

/// The EHR id every row of a query belongs to, or `None`.
///
/// Its containment tree is rooted at one `EHR` source, and that source's own
/// predicate or a top-level conjunct of its `WHERE` clause holds
/// `ehr_id/value` equal to a string literal or a bound string parameter.
///
/// The access evaluator decides care for that one EHR instead of binding the
/// caller's whole care census into the statement (#5699). No openEHR spec
/// governs this: our own design.
pub(crate) fn pinned_ehr(ir: &QueryIr, params: &Params) -> Option<String> {
    fn conjunct(filter: &ir::Expr, ehr: usize) -> Option<&Operand> {
        match filter {
            ir::Expr::And(a, b) => conjunct(a, ehr).or_else(|| conjunct(b, ehr)),
            ir::Expr::Compare {
                lhs:
                    Operand::Path(PathTarget::Ehr {
                        source,
                        field: EhrField::EhrId | EhrField::Whole,
                    }),
                op: CompOp::Eq,
                rhs,
                ..
            } if source.0 == ehr => Some(rhs),
            _ => None,
        }
    }
    let ContainsTree::Operand { source, .. } = &ir.contains else {
        return None;
    };
    let Some(Source::Ehr(ehr)) = ir.sources.get(source.0) else {
        return None;
    };
    let text = |lit: &TypedLit| match lit {
        TypedLit::String(s) => Some(s.clone()),
        _ => None,
    };
    let param = |name: &str| match params.get(name) {
        Some(ParamValue::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let in_predicate = ehr
        .constraint
        .predicates
        .iter()
        .filter(|p| p.field == EhrField::EhrId && p.op == CompOp::Eq)
        .find_map(|p| match p.value.bind()? {
            Bind::Literal(lit) => text(lit),
            Bind::Param(name) => param(name),
        });
    in_predicate.or_else(
        || match ir.filter.as_ref().and_then(|f| conjunct(f, source.0))? {
            Operand::Literal(lit) => text(lit),
            Operand::Param(name) => param(name),
            _ => None,
        },
    )
}
