// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The hidden columns that name what a statement served, for its access
//! record: the EHRs, the version locators, and the parties with their
//! classes (EHDS Art. 9 and Annex II 3.2).
//!
//! They stand after the projection and no caller sees them. No openEHR spec
//! governs them: our own design.

use sea_query::Expr;

use crate::access_log::member::PartyClass;
use crate::aql::ir::{QueryDomain, QueryIr, SelectValue, Source};
use crate::db::iden::VersionRow;

use super::Builder;
use super::expr::{col, iden};

impl Builder<'_> {
    /// Append the hidden access-logging columns: the EHR id of each bound
    /// `EHR` source and each bound VO root, after the projection.
    ///
    /// Returns their SQL aliases, or empty for a demographic query, which reads
    /// no EHR, and when this plan cannot carry them: `SELECT DISTINCT`, where
    /// an extra column changes which rows are distinct. An aggregate
    /// projection, where an ungrouped column is not valid SQL, carries per row
    /// the array of the distinct EHRs its aggregate read instead, so each EHR
    /// that contributed is named (#5639).
    /// The contract is on [`super::ACCESS_EHR_PREFIX`].
    ///
    /// Beside each, for a query a request judges, it appends whether that EHR
    /// carries `EHR_ACCESS` settings ([`super::ACCESS_SETTLED_PREFIX`]),
    /// returned second.
    pub(super) fn build_access_ehr_columns(&mut self, ir: &QueryIr) -> (Vec<String>, Vec<String>) {
        let aggregates = ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        let served = self.served_ehr_ids();
        if ir.domain != QueryDomain::Clinical || ir.distinct || served.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut aliases = Vec::with_capacity(served.len());
        let mut settled = Vec::with_capacity(served.len());
        for (i, ehr) in served.into_iter().enumerate() {
            let alias = format!("{}{i}", super::ACCESS_EHR_PREFIX);
            // NOTE: our own design (#5588), only a query a request judges records grounds,
            // so only its statement asks which served EHRs carry settings.
            if self.ctx.ehr_access.groups().is_some() {
                let flag = format!("{}{i}", super::ACCESS_SETTLED_PREFIX);
                let held = super::access::settled(&self.ctx.ehr_access, ehr.clone());
                let held = if aggregates {
                    contributing(ehr.clone(), Some(held))
                } else {
                    held
                };
                self.q.expr_as(held, iden(flag.as_str()));
                settled.push(flag);
            }
            // NOTE: our own design (#5639), every EHR whose data an aggregate read is accessed
            // (EHDS Art. 9), so the aggregate names them as an array beside its own columns.
            let ehr = if aggregates {
                contributing(ehr, None)
            } else {
                ehr
            };
            self.q.expr_as(ehr, iden(alias.as_str()));
            aliases.push(alias);
        }
        (aliases, settled)
    }

    /// Append the hidden version-locator columns: one `(vo_id, sys_version)`
    /// pair per bound VO root, under the same two exclusions as the access-EHR
    /// columns, so the origins of the served data aggregate over exactly the
    /// version rows that were served (#3212).
    pub(super) fn build_access_version_columns(&mut self, ir: &QueryIr) -> Vec<(String, String)> {
        let aggregates = ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        let roots = self.served_roots();
        if ir.distinct || aggregates || roots.is_empty() {
            return Vec::new();
        }
        let mut aliases = Vec::with_capacity(roots.len());
        // NOTE: our own design (#7630), the locator names the version row the root was served
        // through: a root's node rows carry the content key, an earlier version's when its content is shared.
        for (i, (_, version)) in roots.iter().enumerate() {
            let vo = format!("{}{i}", super::ACCESS_VO_PREFIX);
            let sv = format!("{}{i}", super::ACCESS_SV_PREFIX);
            self.q
                .expr_as(col(version, VersionRow::VoId), iden(vo.as_str()));
            self.q
                .expr_as(col(version, VersionRow::SysVersion), iden(sv.as_str()));
            aliases.push((vo, sv));
        }
        aliases
    }

    /// Append, for a demographic statement whose rows carry the version
    /// locators of its first `located` roots, the class of the object each
    /// names where the root admits several, and return where each class is read
    /// ([`super::ACCESS_CLASS_PREFIX`]).
    pub(super) fn build_access_class_columns(
        &mut self,
        ir: &QueryIr,
        located: usize,
    ) -> Vec<super::ServedClass> {
        if ir.domain != QueryDomain::Demographic {
            return Vec::new();
        }
        let roots = self.served_roots();
        let mut classes = Vec::with_capacity(located);
        for (i, (_, version)) in roots.iter().enumerate().take(located) {
            classes.push(if let Some(class) = self.root_class(version) {
                super::ServedClass::Known(class)
            } else {
                let alias = format!("{}{i}", super::ACCESS_CLASS_PREFIX);
                self.q
                    .expr_as(col(version, VersionRow::Kind), iden(alias.as_str()));
                super::ServedClass::Column(alias)
            });
        }
        classes
    }

    /// The one class of party the root bound as the version alias `version`
    /// admits; `None` for one that admits several, and for a
    /// `PARTY_RELATIONSHIP`, which a party may hold in its own version (RM
    /// demographic §Party Relationships).
    fn root_class(&self, version: &str) -> Option<PartyClass> {
        let (sid, _) = self.vo_alias.iter().find(|(_, alias)| *alias == version)?;
        let Some(Source::Rm(root)) = self.ir.sources.get(*sid) else {
            return None;
        };
        match root.rm_type.names() {
            [one] => PartyClass::of_name(one).filter(|class| {
                !matches!(class, PartyClass::PartyRelationship | PartyClass::Party)
            }),
            _ => None,
        }
    }

    /// Append, for a demographic aggregate, per bound VO root the array of the
    /// distinct containers the aggregate read, so each party that contributed
    /// is named as a clinical aggregate names its EHRs; empty for any other
    /// projection and for a `SELECT DISTINCT` ([`super::ACCESS_OBJECT_PREFIX`]).
    pub(super) fn build_access_object_columns(
        &mut self,
        ir: &QueryIr,
    ) -> Vec<(String, Option<PartyClass>)> {
        let aggregates = ir
            .select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        if ir.domain != QueryDomain::Demographic || ir.distinct || !aggregates {
            return Vec::new();
        }
        let roots = self.served_roots();
        let mut aliases = Vec::with_capacity(roots.len());
        for (i, (_, version)) in roots.iter().enumerate() {
            let alias = format!("{}{i}", super::ACCESS_OBJECT_PREFIX);
            // NOTE: EHDS Art. 9(1), every party whose data an aggregate read is accessed.
            let (class, id) = (self.root_class(version), col(version, VersionRow::VoId));
            let id = if class.is_some() {
                id
            } else {
                Expr::cust_with_exprs(
                    "$1 || '/' || $2::text",
                    [col(version, VersionRow::Kind), id],
                )
            };
            self.q.expr_as(bounded(id), iden(alias.as_str()));
            aliases.push((alias, class));
        }
        aliases
    }
}

/// The distinct containers `id` names among the rows a demographic aggregate
/// reads, as an array of at most one more than [`super::MAX_NAMED_PARTIES`],
/// which tells an aggregate that read more.
fn bounded(id: Expr) -> Expr {
    const {
        assert!(
            super::MAX_NAMED_PARTIES == 10_000,
            "the slice ends one past it"
        );
    };
    // NOTE: `sea_query` 1.0 reads `[...]` in a custom expression as one quoted name, so a
    // placeholder in a slice is never bound and the end is written out.
    Expr::cust_with_exprs(
        "(array_agg(DISTINCT $1) FILTER (WHERE $2 IS NOT NULL))[1:10001]",
        [id.clone(), id],
    )
}

/// The distinct EHRs `id` names among the rows an aggregate reads, as an
/// array, each only where `held` holds when one is given (#5639).
fn contributing(id: Expr, held: Option<Expr>) -> Expr {
    match held {
        None => Expr::cust_with_exprs(
            "array_agg(DISTINCT $1) FILTER (WHERE $2 IS NOT NULL)",
            [id.clone(), id],
        ),
        Some(held) => Expr::cust_with_exprs(
            "array_agg(DISTINCT $1) FILTER (WHERE $2 IS NOT NULL AND $3)",
            [id.clone(), id, held],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The array a demographic aggregate carries ends one past the most
    /// parties a record names, so an aggregate over any number stays bounded.
    #[test]
    fn the_containers_of_an_aggregate_are_bounded() {
        let mut query = sea_query::Query::select();
        query.expr(bounded(col("v", VersionRow::VoId)));
        let (sql, values) = query.build(sea_query::PostgresQueryBuilder);
        assert_eq!(
            sql,
            r#"SELECT (array_agg(DISTINCT "v"."vo_id") FILTER (WHERE "v"."vo_id" IS NOT NULL))[1:10001]"#
        );
        assert!(values.0.is_empty(), "the statement binds nothing");
    }
}
