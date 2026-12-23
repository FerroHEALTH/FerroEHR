// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry a condition on the committer's party gives a statement (#8125).
//!
//! A top-level conjunct that holds
//! `v/commit_audit/committer/external_ref/id/value` to one of a list of
//! strings implies that the version's commit audit is one of those parties'
//! audits. The entry states that as a FROM item the planner can start from:
//! the audits whose committer refers to one of them, by
//! `idx_commit_audit_shared_committer` and `idx_commit_audit_shared_time`
//! for a committer the audits share, and by `idx_commit_audit_committer` for
//! one an audit holds itself. The view the conjunct reads joins the two with
//! a `COALESCE`, which no index serves.
//!
//! The conjunct itself stays in the statement, so the entry removes work and
//! no row, and an audit is in the item at most once, so it adds none. A
//! conjunct under `OR` or `NOT` implies nothing on its own and gets no entry.
//! No openEHR spec governs access paths: our own design.

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait as _, Query, SelectStatement, UnionType};

use crate::aql::ir::{self, Bind, Operand, PathTarget, QueryDomain, VersionField};
use crate::db::iden::{CommitAudit, VersionRow};

use super::Builder;
use super::anchor::{SetElement, in_hidden_set};
use super::expr::{COMMITTER_REF_ID, col, iden, json_text};

/// `commit_audit_facts` — the facts of every commit audit, which the
/// `commit_audit` view reads with their shared part.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
enum CommitAuditFacts {
    /// The `commit_audit_facts` table itself.
    #[iden = "commit_audit_facts"]
    Table,
    /// `id` — the audit row id (a uuidv7).
    Id,
    /// `shared` — the `commit_audit_shared` row of the audit.
    Shared,
    /// `committer` — the canonical `PARTY_PROXY` of a committer in a patient
    /// context, as JSONB, when the shared part holds none.
    Committer,
}

/// `commit_audit_shared` — the parts of commit audits that name no record
/// subject, one row for each distinct content.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
enum CommitAuditShared {
    /// The `commit_audit_shared` table itself.
    #[iden = "commit_audit_shared"]
    Table,
    /// `id` — the row id.
    Id,
    /// `committer` — the canonical `PARTY_PROXY` of a committer outside a
    /// patient context, as JSONB.
    Committer,
}

/// One entry: the item, its alias, and the version row it links to.
struct CommitterEntry {
    alias: String,
    version: String,
    select: SelectStatement,
}

impl Builder<'_> {
    /// Joins to the flat FROM the entry of each conjunct on the committer's
    /// party. Only a clinical statement has one: the clinical store alone
    /// holds the indexes.
    pub(super) fn enter_through_committers(&mut self, filter: &ir::Expr) {
        if self.ir.domain != QueryDomain::Clinical {
            return;
        }
        for entry in self.committer_entries(filter) {
            let link = col(&entry.alias, CommitAudit::Id)
                .eq(col(&entry.version, VersionRow::CommitAuditId));
            self.q
                .from_subquery(entry.select, iden(entry.alias.as_str()));
            self.q.and_where(link);
        }
    }

    /// The entries of the top-level conjuncts of `filter`, in their order.
    fn committer_entries(&mut self, filter: &ir::Expr) -> Vec<CommitterEntry> {
        let mut entries = Vec::new();
        let mut conjuncts = vec![filter];
        while let Some(expr) = conjuncts.pop() {
            let found = match expr {
                ir::Expr::And(a, b) => {
                    conjuncts.push(b);
                    conjuncts.push(a);
                    continue;
                }
                ir::Expr::Compare {
                    lhs: Operand::Path(PathTarget::Version { source, field }),
                    op: CompOp::Eq,
                    rhs,
                    ..
                } if *field == VersionField::CommitterRefId => match rhs {
                    Operand::Literal(lit) => self
                        .anchor_text(&Bind::Literal(lit.clone()))
                        .map(|text| (source, vec![text.to_owned()])),
                    Operand::Param(name) => self
                        .param_text(name)
                        .map(|text| (source, vec![text.to_owned()])),
                    Operand::Path(_) | Operand::Function { .. } => None,
                },
                // NOTE: AQL QUERY master03 §matches: a value list holds when the path
                // matches one of its items, so it reads as that many equalities.
                ir::Expr::Matches {
                    path: PathTarget::Version { source, field },
                    values,
                    ..
                } if *field == VersionField::CommitterRefId && !values.is_empty() => values
                    .iter()
                    .map(|bind| self.anchor_text(bind).map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .map(|texts| (source, texts)),
                _ => None,
            };
            let Some((source, texts)) = found else {
                continue;
            };
            let Some(version) = self.version_vo.get(&source.0).cloned() else {
                continue;
            };
            let alias = format!("ca{}", self.next_ctr());
            let select = audits_of(&alias, &texts);
            entries.push(CommitterEntry {
                alias,
                version,
                select,
            });
        }
        entries
    }
}

/// The ids of the commit audits whose committer refers to a party one of
/// `texts` names, each once.
///
/// They are those of a shared part that holds the committer, and those that
/// hold one themselves, which the view reads first.
fn audits_of(alias: &str, texts: &[String]) -> SelectStatement {
    let (facts, shared, own) = (
        format!("{alias}_f"),
        format!("{alias}_s"),
        format!("{alias}_o"),
    );
    let named = |reference: Expr| match texts {
        [text] => reference.eq(Expr::val(text.as_str())),
        _ => in_hidden_set(
            reference,
            texts.iter().map(String::as_str),
            SetElement::Text,
        ),
    };
    let committer = col(&shared, CommitAuditShared::Committer);
    let mut parts = Query::select();
    parts
        .expr(col(&shared, CommitAuditShared::Id))
        .from_as(CommitAuditShared::Table, iden(shared.as_str()))
        .and_where(committer.clone().is_not_null())
        .and_where(named(json_text(committer, COMMITTER_REF_ID)));
    let committer = col(&own, CommitAuditFacts::Committer);
    let mut held = Query::select();
    held.expr(col(&own, CommitAuditFacts::Id))
        .from_as(CommitAuditFacts::Table, iden(own.as_str()))
        .and_where(committer.clone().is_not_null())
        .and_where(named(json_text(committer, COMMITTER_REF_ID)));
    let mut select = Query::select();
    select
        .expr_as(col(&facts, CommitAuditFacts::Id), CommitAudit::Id)
        .from_as(CommitAuditFacts::Table, iden(facts.as_str()))
        .and_where(col(&facts, CommitAuditFacts::Committer).is_null())
        .and_where(col(&facts, CommitAuditFacts::Shared).in_subquery(parts))
        .union(UnionType::All, held);
    select
}
