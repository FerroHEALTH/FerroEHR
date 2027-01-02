// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The hidden columns that name what a statement served, for its access
//! record: the EHRs, the version locators, and the parties with their
//! classes (EHDS Art. 9 and Annex II 3.2).
//!
//! They stand after the projection and no caller sees them. No openEHR spec
//! governs them: our own design.

use sea_query::{Expr, Query, SelectStatement};

use crate::access_log::member::PartyClass;
use crate::aql::ir::{PathTarget, QueryDomain, QueryIr, SelectValue, Source, VersionField};
use crate::db::iden::{AccessSettings, Ehr, Node, VersionRow};

use super::Builder;
use super::expr::{col, derived_col, iden};

impl Builder<'_> {
    /// Every bound versioned-object root as a `(node, version)` alias pair:
    /// the group roots, then the `OR` branch roots.
    pub(super) fn served_roots(&self) -> Vec<(String, String)> {
        self.group_roots
            .iter()
            .cloned()
            .zip(self.group_vos.iter().cloned())
            .chain(self.branch_roots.iter().cloned())
            .collect()
    }

    /// The EHR id of every EHR a row of this query is drawn from: each bound
    /// `EHR` source's `id`, then the `ehr_id` of each served root no source
    /// covers.
    ///
    /// A query that reads only the `ehr` row (`FROM EHR e` with no
    /// containment, or an `ehr_status` path) binds no versioned-object root
    /// and still serves the EHR its row names, so the access log
    /// ([`super::ACCESS_EHR_PREFIX`]) reads this one list. A root linked to an `EHR`
    /// source names that source's EHR, so its column would repeat the
    /// source's and its settings probe the source's (#5782). No openEHR spec
    /// governs this: our own design.
    fn served_ehr_ids(&self) -> Vec<Expr> {
        self.ehr_alias
            .values()
            .map(|alias| col(alias, Ehr::Id))
            .chain(
                self.served_roots()
                    .iter()
                    .filter(|(root, _)| !self.roots_linked_to_ehr.contains_key(root))
                    .map(|(root, _)| col(root, Node::EhrId)),
            )
            .collect()
    }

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
    /// Beside each, for a query a request judges, it appends the version of
    /// the `EHR_ACCESS` settings that EHR carries, or for an aggregate and a
    /// pinned query whether it carries some ([`super::ACCESS_SETTLED_PREFIX`]),
    /// returned second.
    pub(super) fn build_access_ehr_columns(&mut self, ir: &QueryIr) -> (Vec<String>, Vec<String>) {
        let aggregates = ir.aggregates();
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
                let condition = &self.ctx.ehr_access;
                // NOTE: our own design (#8936), a row names the version of the settings that
                // filtered it, which a pinned query compares in its statement already.
                let held = if aggregates {
                    let held = super::access::settled(condition, ehr.clone());
                    contributing(ehr.clone(), Some(held))
                } else if condition.pinned().is_some() {
                    super::access::settled(condition, ehr.clone())
                } else {
                    settings_version(ehr.clone())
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
        let aggregates = ir.aggregates();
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

    /// The SELECT columns that hold the id of everything the rows of a `SELECT
    /// DISTINCT` are served from: the `ehr_id` of each `EHR` source, or the
    /// `uid` of each party root of one class; `None` for any other statement
    /// and where one of them is not selected.
    ///
    /// Such a row is of one EHR or party, so its access record names it by the
    /// answer itself, and the statement stays the one the query asks for.
    pub(super) fn build_selected_ids(&self, ir: &QueryIr) -> Option<Vec<super::SelectedId>> {
        if !ir.distinct {
            return None;
        }
        let column = |names: &dyn Fn(&PathTarget) -> bool| {
            ir.select
                .iter()
                .position(|c| matches!(&c.value, SelectValue::Path(target) if names(target)))
        };
        let roots = self.served_roots();
        let ids: Vec<super::SelectedId> = match ir.domain {
            QueryDomain::Clinical => {
                if roots
                    .iter()
                    .any(|(root, _)| !self.roots_linked_to_ehr.contains_key(root))
                {
                    return None;
                }
                self.ehr_alias
                    .keys()
                    .map(|sid| {
                        Some(super::SelectedId {
                            column: super::one_ehr::ehr_id_column(ir, *sid)?,
                            class: None,
                        })
                    })
                    .collect::<Option<_>>()?
            }
            QueryDomain::Demographic => roots
                .iter()
                .map(|(_, version)| {
                    let class = self.root_class(version)?;
                    let column = column(&|target| self.names_version(target, version))?;
                    Some(super::SelectedId {
                        column,
                        class: Some(class),
                    })
                })
                .collect::<Option<_>>()?,
        };
        (!ids.is_empty()).then_some(ids)
    }

    /// Whether `target` is the `uid/value` of the version alias `version`.
    pub(super) fn names_version(&self, target: &PathTarget, version: &str) -> bool {
        match target {
            PathTarget::Data(leaf) => self.version_uid_leaf(leaf) == Some((version, false)),
            PathTarget::Version {
                source,
                field: VersionField::Uid,
            } => self.version_vo.get(&source.0).is_some_and(|v| v == version),
            PathTarget::Version { .. }
            | PathTarget::Ehr { .. }
            | PathTarget::EhrStatus(_)
            | PathTarget::Attestations { .. } => false,
        }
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
    ///
    /// It reads the rows of the statement as built so far, so it comes after
    /// the WHERE clause and before the order and the page.
    pub(super) fn build_access_object_columns(
        &mut self,
        ir: &QueryIr,
    ) -> Vec<(String, Option<PartyClass>)> {
        let aggregates = ir.aggregates();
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
            let named = bounded(self.q.clone(), id);
            self.q.expr_as(named, iden(alias.as_str()));
            aliases.push((alias, class));
        }
        aliases
    }
}

/// The distinct containers `id` names among the rows `read`, the FROM and WHERE
/// of a demographic aggregate, as an array; `NULL` when the aggregate read more
/// than [`super::MAX_NAMED_PARTIES`] rows.
///
/// The array is a subquery of its own, so the aggregate keeps its plan and
/// collects nothing: the rows are read again up to the bound, at the one
/// snapshot of the statement, and past the bound not at all.
fn bounded(mut read: SelectStatement, id: Expr) -> Expr {
    let most = u64::try_from(super::MAX_NAMED_PARTIES).unwrap_or(u64::MAX);
    read.clear_selects();
    read.expr_as(id, iden("id")).limit(most);
    let mut named = Query::select();
    named
        .expr(contributing(derived_col("served", "id"), None))
        .from_subquery(read, iden("served"));
    // NOTE: PostgreSQL 19 §9.18.1, a CASE evaluates no subexpression its result does not need,
    // so the subquery runs only once the count is known to be in the bound.
    Expr::cust_with_exprs(
        "CASE WHEN count(*) <= $1 THEN COALESCE($2, '{}') END",
        [
            Expr::val(i64::try_from(most).unwrap_or(i64::MAX)),
            Expr::SubQuery(None, Box::new(named.into())),
        ],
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

/// The version of the `EHR_ACCESS` settings the EHR `target` carries, NULL for
/// one without: one probe of the settings row by its key, as
/// [`super::access::settled`] probes it.
fn settings_version(target: Expr) -> Expr {
    let mut row = super::access::settings_row(target);
    row.clear_selects();
    row.expr(col(super::access::SETTINGS, AccessSettings::SysVersion));
    Expr::SubQuery(None, Box::new(row.into()))
}

#[cfg(test)]
mod tests {

    use sea_query::ExprTrait as _;

    use super::*;

    /// The array a demographic aggregate carries is read by a subquery of the
    /// aggregate's own rows that stops at the bound.
    #[test]
    fn the_containers_of_an_aggregate_are_bounded() {
        let mut read = Query::select();
        read.expr(Expr::cust("count(*)"))
            .from_as(VersionRow::Table, iden("v"))
            .and_where(col("v", VersionRow::SysVersion).eq(7));
        let mut query = Query::select();
        query.expr(bounded(read, col("v", VersionRow::VoId)));
        assert_eq!(
            query.to_string(sea_query::PostgresQueryBuilder),
            "SELECT CASE WHEN count(*) <= 10000 THEN COALESCE((SELECT array_agg(DISTINCT \"served\".\"id\") \
             FILTER (WHERE \"served\".\"id\" IS NOT NULL) FROM (SELECT \"v\".\"vo_id\" AS \"id\" \
             FROM \"version\" AS \"v\" WHERE \"v\".\"sys_version\" = 7 LIMIT 10000) AS \"served\"), '{}') END"
        );
    }
}
