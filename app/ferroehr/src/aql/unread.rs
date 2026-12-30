// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which queries read what the caller's `composition-` read scopes do not cover,
//! so that no row could answer them (SMART on openEHR `master08-scopes.adoc`
//! §Resource Scopes).
//!
//! Only the scopes and the query with its parameters decide it, never the store,
//! so the answer tells nothing of a record. A query a row may still answer is let
//! through, and the statement holds each row to the scopes
//! ([`crate::aql::sql::composition_reads`]). The draft is silent on how a scope
//! bounds a query: our own design (#8752).

use openehr_query::lexer::CompOp;

use super::constraints::{TEMPLATE_PATH, holds_no_content};
use super::ir::{
    Bind, ContainsTree, Expr, Link, NodeConstraint, Operand, ParamValue, Params, PathTarget,
    QueryDomain, QueryIr, RmSource, Source, TypedLit,
};
use super::sql::composition_reads::CompositionReads;

/// What a query reads that its caller's `composition-` read scopes do not cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// COMPOSITIONs: the caller holds no `composition-` scope with read permission.
    Compositions,
    /// The EHR's own data, which is of no template, so a scope on some
    /// templates does not cover it.
    EhrData,
    /// The one template, or each of the templates, the query asks for.
    Templates,
}

/// What the caller of `reads` lacks for `ir` under `params`; `None` when a row may
/// answer it. A path into the `EHR_STATUS` of an `EHR` needs what a read of the
/// `EHR_STATUS` needs, wherever the query holds it.
#[must_use]
pub fn unread(reads: &CompositionReads, ir: &QueryIr, params: &Params) -> Option<Unread> {
    if ir.domain != QueryDomain::Clinical {
        return None;
    }
    let lacking = unread_ehr_data(reads)?;
    if lacking == Unread::Compositions {
        return Some(lacking);
    }
    let mut of_status = false;
    ir.for_each_path(&mut |path| of_status |= matches!(path, PathTarget::EhrStatus(_)));
    if of_status || !of_templates(&ir.contains, &ir.sources, &|_| true) {
        return Some(Unread::EhrData);
    }
    let asked = Asked {
        reads,
        params,
        sources: &ir.sources,
    };
    let answered = of_templates(&ir.contains, &ir.sources, &|rm| asked.node(rm))
        && ir
            .filter
            .as_ref()
            .is_none_or(|filter| asked.may_hold(filter));
    (!answered).then_some(Unread::Templates)
}

/// What the caller of `reads` lacks to read the EHR's own data; `None` when it
/// reads every template.
#[must_use]
pub fn unread_ehr_data(reads: &CompositionReads) -> Option<Unread> {
    if reads.every() {
        None
    } else if reads.none() {
        Some(Unread::Compositions)
    } else {
        Some(Unread::EhrData)
    }
}

/// Whether COMPOSITIONs alone can decide a row of `tree`, each COMPOSITION operand
/// one that `admitted` admits: each operand that must be there is one, is inside
/// one, or is the `EHR` or the `VERSION` that contains one.
fn of_templates(
    tree: &ContainsTree,
    sources: &[Source],
    admitted: &impl Fn(&RmSource) -> bool,
) -> bool {
    match tree {
        ContainsTree::And(left, right) => {
            of_templates(left, sources, admitted) && of_templates(right, sources, admitted)
        }
        ContainsTree::Or(left, right) => {
            of_templates(left, sources, admitted) || of_templates(right, sources, admitted)
        }
        ContainsTree::Operand { source, contained } => {
            let held = contained
                .as_deref()
                .filter(|contained| contained.link == Link::Contains)
                .map(|contained| &contained.tree);
            let own = match sources.get(source.0) {
                Some(Source::Ehr(_)) => held.is_some(),
                Some(Source::Rm(rm)) => {
                    !holds_no_content(&rm.rm_type) && (!is_composition(rm) || admitted(rm))
                }
                Some(Source::Version(_)) | None => true,
            };
            own && held.is_none_or(|tree| of_templates(tree, sources, admitted))
        }
    }
}

/// Whether `rm` binds a COMPOSITION and nothing else, whose template is the one a
/// scope is judged on.
fn is_composition(rm: &RmSource) -> bool {
    rm.rm_type.is_singleton() && rm.rm_type.contains("COMPOSITION")
}

/// The templates a query asks for, held to what its caller reads.
struct Asked<'a> {
    reads: &'a CompositionReads,
    params: &'a Params,
    sources: &'a [Source],
}

impl Asked<'_> {
    /// Whether `value` can be a template read; a value that is no string is left to
    /// the statement.
    fn covers(&self, value: &Bind) -> bool {
        match value {
            Bind::Literal(TypedLit::String(id)) => self.reads.covers(id),
            Bind::Param(name) => match self.params.get(name) {
                Some(ParamValue::Str(id)) => self.reads.covers(id),
                _ => true,
            },
            Bind::Literal(_) => true,
        }
    }

    /// Whether the predicate of the COMPOSITION operand `rm` admits a template read.
    fn node(&self, rm: &RmSource) -> bool {
        self.constraint(&rm.constraint)
    }

    /// Whether `constraint` admits a template read.
    fn constraint(&self, constraint: &NodeConstraint) -> bool {
        let named = constraint
            .standard
            .iter()
            .filter(|asked| asked.op == CompOp::Eq && is_template_id(&asked.path.names))
            .filter_map(|asked| asked.value.bind());
        named.into_iter().all(|value| self.covers(value))
            && constraint
                .any_of
                .iter()
                .all(|members| members.iter().any(|member| self.constraint(member)))
    }

    /// Whether `filter` can hold for COMPOSITIONs of templates read. What is under a
    /// `NOT`, and each condition on anything but a template, may.
    fn may_hold(&self, filter: &Expr) -> bool {
        match filter {
            Expr::And(left, right) => self.may_hold(left) && self.may_hold(right),
            Expr::Or(left, right) => self.may_hold(left) || self.may_hold(right),
            Expr::Compare {
                lhs,
                op: CompOp::Eq,
                rhs,
                ..
            } => match (lhs, rhs) {
                (Operand::Path(path), other) | (other, Operand::Path(path))
                    if self.is_template(path) =>
                {
                    match other {
                        Operand::Literal(literal) => self.covers(&Bind::Literal(literal.clone())),
                        Operand::Param(name) => self.covers(&Bind::Param(name.clone())),
                        Operand::Path(_) | Operand::Function { .. } => true,
                    }
                }
                _ => true,
            },
            Expr::Matches { path, values, .. } => {
                !self.is_template(path) || values.iter().any(|value| self.covers(value))
            }
            Expr::Compare { .. }
            | Expr::Exists(_)
            | Expr::Like { .. }
            | Expr::Const(_)
            | Expr::Not(_) => true,
        }
    }

    /// Whether `path` is the template id of a COMPOSITION operand.
    fn is_template(&self, path: &PathTarget) -> bool {
        matches!(path, PathTarget::Data(leaf)
            if leaf.anchor.is_empty()
                && leaf.fragment.iter().map(|step| step.name.as_str()).eq(TEMPLATE_PATH)
                && matches!(self.sources.get(leaf.source.0),
                    Some(Source::Rm(rm)) if is_composition(rm)))
    }
}

/// Whether the attributes `names` lead to the template id of their object.
fn is_template_id(names: &[String]) -> bool {
    names.iter().map(String::as_str).eq(TEMPLATE_PATH)
}

#[cfg(test)]
mod tests {
    use super::{CompositionReads, ParamValue, Params, Unread};
    use crate::config::profile::SpecProfile;

    /// What a caller reading the templates `patterns` lacks for `aql`, whose
    /// `$t` is `b.v1`.
    fn unread(patterns: &[&str], aql: &str) -> Option<Unread> {
        let ast = openehr_query::parser::parse_str(aql).expect("the query parses");
        let ir = crate::aql::lower_query(&ast, SpecProfile::Development).expect("the query plans");
        let params = Params::default().with("t", ParamValue::Str("b.v1".to_owned()));
        let reads = CompositionReads::of_patterns(patterns.iter().copied());
        super::unread(&reads, &ir, &params)
    }

    /// Asserts what a caller of `a.v1` lacks for each of `queries`, and that a
    /// caller of every template lacks nothing.
    fn assert_lacks(expected: Option<Unread>, queries: &[&str]) {
        for aql in queries {
            assert_eq!(unread(&["a.v1"], aql), expected, "{aql}");
            assert_eq!(unread(&["*"], aql), None, "{aql}");
        }
    }

    #[test]
    fn a_caller_that_reads_no_template_is_refused_every_clinical_query() {
        for aql in [
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
            "SELECT COUNT(*) FROM EHR e",
            "SELECT o/uid/value FROM OBSERVATION o",
        ] {
            assert_eq!(unread(&[], aql), Some(Unread::Compositions), "{aql}");
        }
        assert_eq!(unread(&[], "SELECT p/uid/value FROM PERSON p"), None);
    }

    #[test]
    fn a_caller_that_reads_some_templates_is_refused_the_data_of_the_ehr() {
        assert_lacks(
            Some(Unread::EhrData),
            &[
                "SELECT e/ehr_id/value FROM EHR e",
                "SELECT e/ehr_id/value FROM EHR e NOT CONTAINS COMPOSITION c",
                "SELECT s/uid/value FROM EHR e CONTAINS EHR_STATUS s",
                "SELECT f/uid/value FROM EHR e CONTAINS FOLDER f CONTAINS COMPOSITION c",
                "SELECT s/uid/value FROM EHR e CONTAINS VERSION v CONTAINS EHR_STATUS s",
                "SELECT c/uid/value FROM EHR e CONTAINS (COMPOSITION c AND EHR_STATUS s)",
            ],
        );
    }

    #[test]
    fn a_path_into_the_ehr_status_needs_what_the_ehr_status_needs() {
        assert_lacks(
            Some(Unread::EhrData),
            &[
                "SELECT e/ehr_status/is_queryable FROM EHR e CONTAINS COMPOSITION c",
                "SELECT MAX(e/ehr_status/subject/external_ref/id/value) \
                 FROM EHR e CONTAINS COMPOSITION c",
                "SELECT CONCAT(e/ehr_status/subject/external_ref/id/value, '-') \
                 FROM EHR e CONTAINS COMPOSITION c",
                "SELECT DISTINCT e/ehr_status/subject/external_ref/namespace \
                 FROM EHR e CONTAINS COMPOSITION c",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE e/ehr_status/is_queryable = true",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE e/ehr_status/subject/external_ref/id/value = 'x'",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE NOT e/ehr_status/subject/external_ref/id/value = 'x' OR c/name/value = 'y'",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 ORDER BY e/ehr_status/subject/external_ref/namespace",
            ],
        );
    }

    #[test]
    fn a_caller_is_refused_a_template_it_does_not_read() {
        assert_lacks(
            Some(Unread::Templates),
            &[
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE c/archetype_details/template_id/value = 'b.v1'",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE c/archetype_details/template_id/value = $t AND c/name/value = 'y'",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE c/archetype_details/template_id/value matches {'b.v1', 'c.v1'}",
                "SELECT c/uid/value FROM EHR e \
                 CONTAINS COMPOSITION c[archetype_details/template_id/value='b.v1']",
            ],
        );
    }

    #[test]
    fn a_caller_that_reads_some_templates_queries_what_they_may_hold() {
        assert_lacks(
            None,
            &[
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
                "SELECT c/uid/value FROM COMPOSITION c",
                "SELECT o/uid/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
                 CONTAINS OBSERVATION o",
                "SELECT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c OR EHR_STATUS s)",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE c/archetype_details/template_id/value matches {'a.v1', 'b.v1'}",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE c/archetype_details/template_id/value = $t OR c/name/value = 'y'",
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                 WHERE NOT c/archetype_details/template_id/value = 'b.v1'",
            ],
        );
    }
}
