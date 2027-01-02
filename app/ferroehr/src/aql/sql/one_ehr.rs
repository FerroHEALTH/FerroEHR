// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHRs a query names: the one it is pinned to, and those its result says.

use openehr_query::lexer::CompOp;

use crate::aql::ir::{
    self, Bind, ContainsTree, EhrField, Operand, ParamValue, Params, PathTarget, QueryIr,
    SelectValue, Source, TypedLit,
};

/// The SELECT column of `ir` that holds the `ehr_id` of its `EHR` source
/// `ehr`, or `None` where it selects none.
pub(super) fn ehr_id_column(ir: &QueryIr, ehr: usize) -> Option<usize> {
    ir.select.iter().position(|c| {
        matches!(&c.value, SelectValue::Path(PathTarget::Ehr { source, field: EhrField::EhrId })
            if source.0 == ehr)
    })
}

/// Whether every result of `ir` says which EHRs its rows were served from.
///
/// A `SELECT DISTINCT` carries no column beside its own
/// ([`super::ACCESS_EHR_PREFIX`]), so it says it where its containment tree is
/// rooted at one `EHR` source, which every object it binds then belongs to, it
/// selects the `ehr_id` of each `EHR` source, and no `OR` binds an object on
/// one side alone. No openEHR spec governs this: our own design (#8920).
pub(crate) fn names_its_ehrs(ir: &QueryIr) -> bool {
    fn has_either(tree: &ContainsTree) -> bool {
        match tree {
            ContainsTree::Or(..) => true,
            ContainsTree::And(a, b) => has_either(a) || has_either(b),
            ContainsTree::Operand { contained, .. } => {
                contained.as_ref().is_some_and(|c| has_either(&c.tree))
            }
        }
    }
    let is_ehr = |source: &Source| matches!(source, Source::Ehr(_));
    let rooted = matches!(&ir.contains, ContainsTree::Operand { source, .. }
        if ir.sources.get(source.0).is_some_and(is_ehr));
    let mut ehrs = ir.sources.iter().enumerate().filter(|(_, s)| is_ehr(s));
    !ir.distinct
        || (rooted
            && !has_either(&ir.contains)
            && ehrs.all(|(ehr, _)| ehr_id_column(ir, ehr).is_some()))
}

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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::access_eval::condition::AccessCondition;
    use crate::aql::lineage::ArchetypeLineage;
    use crate::aql::sql::readers::{CareRelationships, EhrAccessReaders, PolicyParties};
    use crate::aql::sql::{EhrScopeKind, SqlCtx, build, composition_reads::CompositionReads};

    /// Whether the statement of `ir` lets its result say whom a `SELECT DISTINCT` served.
    fn statement_names(ir: &QueryIr) -> bool {
        let ctx = SqlCtx {
            ehr_ids: Vec::new(),
            ehr_scope_kind: EhrScopeKind::Named,
            ehr_access: AccessCondition::default(),
            limit: None,
            offset: None,
            archetype_lineage: Arc::new(ArchetypeLineage::default()),
            policy_parties: PolicyParties::Served,
            access_settings: EhrAccessReaders::Every,
            own_records: None,
            caseload: None,
            care_relationships: CareRelationships::default(),
            composition_reads: CompositionReads::Every,
        };
        let prepared = build(ir, &Params::default(), &ctx).expect("the query builds");
        prepared.layout.selected_ids.is_some()
    }

    /// An opt-out is lifted only where the result names whom it served, so a
    /// query said to name its EHRs has a statement that does (#8920).
    #[test]
    fn a_distinct_names_its_ehrs_only_where_its_statement_does() {
        for (aql, names) in [
            ("SELECT DISTINCT e/ehr_id/value FROM EHR e", true),
            (
                "SELECT DISTINCT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c",
                true,
            ),
            (
                "SELECT DISTINCT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
                false,
            ),
            ("SELECT DISTINCT c/uid/value FROM COMPOSITION c", false),
            (
                "SELECT DISTINCT e/ehr_id/value FROM EHR e CONTAINS FOLDER f CONTAINS COMPOSITION c",
                true,
            ),
            (
                "SELECT DISTINCT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c AND COMPOSITION d)",
                true,
            ),
            (
                "SELECT DISTINCT e/ehr_id/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o",
                true,
            ),
            (
                "SELECT DISTINCT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c OR COMPOSITION d)",
                false,
            ),
        ] {
            let ast = openehr_query::parser::parse_str(aql).expect("the query parses");
            let ir = crate::aql::lower_query(&ast, crate::config::profile::SpecProfile::default())
                .expect("the query lowers");
            assert_eq!(names_its_ehrs(&ir), names, "{aql}");
            assert!(!names || statement_names(&ir), "{aql}: the statement");
        }
    }
}
