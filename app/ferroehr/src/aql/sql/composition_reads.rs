// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates whose COMPOSITIONs a query's caller may read, by the SMART
//! `composition-` scopes with read permission its credential holds
//! (`master08-scopes.adoc` §Resource Scopes).
//!
//! The draft says what a `composition-` scope covers and is silent on how it
//! bounds a query's rows; a scope never widens access, so the head row of
//! every versioned object a clinical query reads carries the bound beside the
//! access evaluator's condition, and `COUNT`, `LIMIT` and paging see only
//! admitted rows. The EHR's own data, `EHR_STATUS`, `DIRECTORY` and
//! `EHR_ACCESS`, and an `EHR` row no composition of the query is bound under,
//! need a grant on every template, as their routes do. Our own design (#7406).
//!
//! A query of which no row can pass that bound is refused before it runs
//! ([`CompositionReads::unread`], #8752).

use std::sync::Arc;

use sea_query::extension::postgres::PgFunc;
use sea_query::{Expr, ExprTrait};

use super::expr::col;
use crate::aql::constraints::holds_no_content;
use crate::aql::ir::{ContainsTree, Link, QueryDomain, QueryIr, Source};
use crate::db::iden::VoHead;

/// The templates a query's caller reads COMPOSITIONs of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CompositionReads {
    /// Every template: a caller no SMART scope binds, or a read grant on
    /// `*` or `**`.
    #[default]
    Every,
    /// The templates one of these names or patterns matches.
    Matching(Arc<Templates>),
}

/// The templates of [`CompositionReads::Matching`]; none when both lists
/// are empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Templates {
    /// Template ids a pattern with no wildcard names, sorted.
    exact: Vec<String>,
    /// The anchored POSIX regular expression of each wildcard pattern,
    /// sorted.
    patterns: Vec<String>,
}

impl CompositionReads {
    /// The reads of the `composition-` read grants whose template patterns are
    /// `patterns`: a bare `*` or `**` reads every template, a pattern with no
    /// wildcard one template, and any other a glob in which `*` matches a run
    /// within one `::` segment and `**` any run (master08 §Resource Scopes).
    #[must_use]
    pub fn of_patterns<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Self {
        let mut exact = Vec::new();
        let mut globs = Vec::new();
        for pattern in patterns {
            if pattern == "*" || pattern == "**" {
                return Self::Every;
            }
            if pattern.contains('*') {
                globs.push(regex_of(pattern));
            } else {
                exact.push(pattern.to_owned());
            }
        }
        exact.sort_unstable();
        exact.dedup();
        globs.sort_unstable();
        globs.dedup();
        Self::Matching(Arc::new(Templates {
            exact,
            patterns: globs,
        }))
    }

    /// Whether every template is read.
    #[must_use]
    pub fn every(&self) -> bool {
        matches!(self, Self::Every)
    }

    /// What a caller of these reads lacks to receive any row of `ir`, whatever the
    /// store holds; `None` when a row may pass.
    ///
    /// Only the reads and the text of the query decide it, so the answer tells
    /// nothing of a record.
    #[must_use]
    pub fn unread(&self, ir: &QueryIr) -> Option<Unread> {
        if ir.domain != QueryDomain::Clinical {
            return None;
        }
        self.unread_ehr_data().filter(|unread| {
            *unread == Unread::Compositions || !of_templates(&ir.contains, &ir.sources)
        })
    }

    /// What a caller of these reads lacks to receive a row of the EHR's own data;
    /// `None` when every template is read.
    #[must_use]
    pub fn unread_ehr_data(&self) -> Option<Unread> {
        let Self::Matching(templates) = self else {
            return None;
        };
        if templates.exact.is_empty() && templates.patterns.is_empty() {
            return Some(Unread::Compositions);
        }
        Some(Unread::EhrData)
    }

    /// The predicate on the head row `h`: a COMPOSITION of a template read,
    /// and no other kind of object; `None` when every template is read.
    pub(super) fn on_head(&self, h: &str) -> Option<Expr> {
        let Self::Matching(templates) = self else {
            return None;
        };
        let Templates { exact, patterns } = &**templates;
        let template = col(h, VoHead::TemplateId);
        let mut matched = Vec::new();
        if !exact.is_empty() {
            matched.push(
                template
                    .clone()
                    .eq(Expr::from(PgFunc::any(Expr::val(exact.clone())))),
            );
        }
        if !patterns.is_empty() {
            matched.push(Expr::cust_with_exprs(
                "$1 ~ ANY($2)",
                [template, Expr::val(patterns.clone())],
            ));
        }
        let Some(matched) = matched.into_iter().reduce(ExprTrait::or) else {
            return Some(Expr::val(false));
        };
        Some(
            col(h, VoHead::Kind)
                .eq(Expr::val("COMPOSITION"))
                .and(Expr::cust_with_exprs("COALESCE($1, false)", [matched])),
        )
    }
}

/// What a query reads that its caller's `composition-` read scopes admit nothing of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// COMPOSITIONs: the caller holds no `composition-` scope with read permission.
    Compositions,
    /// The EHR's own data, which is of no template, so a scope on some
    /// templates does not cover it.
    EhrData,
}

/// Whether a row of `tree` can be decided by COMPOSITIONs alone, which a scope on
/// some templates may admit: each operand that must be there is one, is inside
/// one, or is the `EHR` or the `VERSION` that contains one.
fn of_templates(tree: &ContainsTree, sources: &[Source]) -> bool {
    match tree {
        ContainsTree::And(left, right) => {
            of_templates(left, sources) && of_templates(right, sources)
        }
        ContainsTree::Or(left, right) => {
            of_templates(left, sources) || of_templates(right, sources)
        }
        ContainsTree::Operand { source, contained } => {
            let held = contained
                .as_deref()
                .filter(|contained| contained.link == Link::Contains)
                .map(|contained| &contained.tree);
            let own = match sources.get(source.0) {
                Some(Source::Ehr(_)) => held.is_some(),
                Some(Source::Rm(rm)) => !holds_no_content(&rm.rm_type),
                Some(Source::Version(_)) | None => true,
            };
            own && held.is_none_or(|tree| of_templates(tree, sources))
        }
    }
}

/// The anchored POSIX regular expression of the glob `pattern`: `**` any
/// run, `*` a run with no `:`, every other character literal.
fn regex_of(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    out.push('^');
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '*' {
            if chars.next_if_eq(&'*').is_some() {
                out.push_str(".*");
            } else {
                out.push_str("[^:]*");
            }
            continue;
        }
        if r"\.+?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('$');
    out
}

#[cfg(test)]
mod tests {
    use super::{CompositionReads, Unread, regex_of};
    use crate::config::profile::SpecProfile;

    /// What a caller reading the templates `patterns` lacks for the query `aql`.
    fn unread(patterns: &[&str], aql: &str) -> Option<Unread> {
        let ast = openehr_query::parser::parse_str(aql).expect("the query parses");
        let ir = crate::aql::lower_query(&ast, SpecProfile::default()).expect("the query plans");
        CompositionReads::of_patterns(patterns.iter().copied()).unread(&ir)
    }

    /// Whether `candidate` is read under the glob `pattern`.
    fn reads(pattern: &str, candidate: &str) -> bool {
        regex::Regex::new(&regex_of(pattern))
            .expect("the translation is a regular expression")
            .is_match(candidate)
    }

    #[test]
    fn a_bare_wildcard_reads_every_template() {
        for pattern in ["*", "**"] {
            assert!(CompositionReads::of_patterns([pattern, "a.v1"]).every());
        }
        assert!(!CompositionReads::of_patterns(["a.v1"]).every());
        assert!(!CompositionReads::of_patterns(std::iter::empty()).every());
    }

    #[test]
    fn a_pattern_with_no_wildcard_names_one_template() {
        let CompositionReads::Matching(templates) =
            CompositionReads::of_patterns(["b.v1", "a.v1", "a.v1"])
        else {
            panic!("named templates are no grant on every template");
        };
        assert_eq!(templates.exact, ["a.v1".to_owned(), "b.v1".to_owned()]);
        assert_eq!(templates.patterns, Vec::<String>::new());
    }

    #[test]
    fn a_single_star_stays_within_one_segment() {
        assert!(reads("org.example::*", "org.example::vitals.v1"));
        assert!(!reads("org.example::*", "org.example::vitals::v1"));
        assert!(!reads("org.example::*", "org.other::vitals.v1"));
        assert!(reads("International*", "International Patient Summary"));
        assert!(!reads(
            "International*",
            "the International Patient Summary"
        ));
    }

    #[test]
    fn a_double_star_crosses_segments() {
        assert!(reads("org.example::**", "org.example::vitals::v1"));
        assert!(reads("**.v1", "org.example::vitals.v1"));
        assert!(!reads("**.v1", "org.example::vitals.v2"));
    }

    #[test]
    fn a_caller_that_reads_no_template_is_refused_every_clinical_query() {
        for aql in [
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
            "SELECT COUNT(*) FROM EHR e",
            "SELECT o/uid/value FROM OBSERVATION o",
        ] {
            assert_eq!(unread(&[], aql), Some(Unread::Compositions), "{aql}");
            assert_eq!(unread(&["*"], aql), None, "{aql}");
        }
        assert_eq!(unread(&[], "SELECT p/uid/value FROM PERSON p"), None);
    }

    #[test]
    fn a_caller_that_reads_some_templates_is_refused_the_data_of_the_ehr() {
        for aql in [
            "SELECT e/ehr_id/value FROM EHR e",
            "SELECT e/ehr_id/value FROM EHR e NOT CONTAINS COMPOSITION c",
            "SELECT s/uid/value FROM EHR e CONTAINS EHR_STATUS s",
            "SELECT f/uid/value FROM EHR e CONTAINS FOLDER f CONTAINS COMPOSITION c",
            "SELECT s/uid/value FROM EHR e CONTAINS VERSION v CONTAINS EHR_STATUS s",
            "SELECT c/uid/value FROM EHR e CONTAINS (COMPOSITION c AND EHR_STATUS s)",
        ] {
            assert_eq!(unread(&["a.v1"], aql), Some(Unread::EhrData), "{aql}");
            assert_eq!(unread(&["*"], aql), None, "{aql}");
        }
    }

    #[test]
    fn a_caller_that_reads_some_templates_queries_what_they_may_hold() {
        for aql in [
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
            "SELECT c/uid/value FROM COMPOSITION c",
            "SELECT o/uid/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS OBSERVATION o",
            "SELECT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c OR EHR_STATUS s)",
        ] {
            assert_eq!(unread(&["a.v1"], aql), None, "{aql}");
        }
    }

    #[test]
    fn every_other_character_is_literal() {
        assert!(reads("a.(b)*", "a.(b)c"));
        assert!(!reads("a.(b)*", "axbc"));
        assert!(!reads("a+*", "aa"));
        assert!(reads("a$^|*", "a$^|z"));
    }
}
