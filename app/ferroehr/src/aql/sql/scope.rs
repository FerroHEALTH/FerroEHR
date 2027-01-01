// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHR scope and the population gate of a lowered query: every
//! versioned-object root and every `EHR` source restricted to the EHRs the
//! query may read (the whole-EHR restriction, the explicit `ehr_ids` scope,
//! the per-EHR access decision), and the
//! `EHR_STATUS.is_queryable` population gate (RM ehr
//! `org.openehr.rm.ehr.ehr_status.adoc`). No openEHR spec governs the join
//! mechanics: our own design.

use sea_query::{Expr, ExprTrait as _, JoinType, Query};

use crate::db::iden::{Ehr, Node};

use super::Builder;
use super::expr::{col, iden};
use super::from::research_objection_clear;

impl Builder<'_> {
    /// Restricts every versioned-object root and every EHR source to the EHRs
    /// the query may read: the whole-EHR restriction, the explicit `ehr_ids`
    /// scope and the per-EHR access decision.
    pub(super) fn apply_ehr_scope(&mut self) {
        // The whole-EHR restriction, at EVERY scope. The per-object predicate
        // covers every version spine (a whole-EHR restriction stamps each
        // `vo_head`), but a bare `FROM EHR e` has no spine, so the `ehr` row
        // carries it. Unlike the objection below, this is not a population-only
        // gate: GDPR Art. 18(2) leaves storage as the only processing a
        // restriction admits (`docs/law/eu/gdpr/text.html`), so naming the
        // `ehr_id` does not make the content answerable.
        for alias in self.ehr_alias.values() {
            self.q.and_where(col(alias, Ehr::RestrictedAt).is_null());
        }
        // Multi-EHR scoping restricts every VO root and every EHR source. A
        // bare `FROM EHR e` (no CONTAINS) has no VO root — the scope
        // must bind the EHR source itself, or a scoped query would run
        // over the whole population (ITS-REST query Request.md: `ehr_id`
        // "used to execute the query within a single EHR context").
        // The access evaluator's per-EHR decision (RM ehr `ehr_access.adoc`
        // §`EHR_ACCESS` Class) binds every VO root and EHR source the way the
        // explicit scope does, so no query shape reaches an EHR it hides.
        let gates = self.gates;
        let targets: Vec<Expr> = self
            .group_roots
            .iter()
            .map(|root| col(root, Node::EhrId))
            .chain(self.ehr_alias.values().map(|alias| col(alias, Ehr::Id)))
            .collect();
        for target in targets {
            if let Some(scoped) = self.ehr_ids_cond(&target) {
                self.q.and_where(scoped);
            }
        }
        // NOTE: master08 §Resource Scopes, our own design (#7406), an EHR row no contained
        // object decides is the EHR's data, which needs a read grant on every template.
        if gates.withholds_bare_ehrs() {
            for alias in self.ehr_alias.values() {
                let linked = self.roots_linked_to_ehr.values().any(|e| e == alias)
                    || self.ehrs_under_or.contains(alias);
                if !linked {
                    self.q.and_where(Expr::val(false));
                }
            }
        }
        for target in self.accessed_ehr_ids() {
            if let Some(gate) = gates.on_ehr_id(&target) {
                self.q.and_where(gate);
            }
        }
        // NOTE: our own design (#5746), a verdict the service judged on a copy of the EHR's
        // settings admits rows only while that copy's revision is the one in force.
        if let Some(pinned) = self.ctx.ehr_access.pinned() {
            self.q.and_where(super::pinned::in_force(pinned));
        }
    }

    /// The group roots no bound `EHR` source covers: a root linked to one
    /// (`version.ehr_id = e.id`) has the source's id as its EHR id.
    fn unlinked_roots(&self) -> Vec<String> {
        self.group_roots
            .iter()
            .filter(|root| !self.roots_linked_to_ehr.contains_key(*root))
            .cloned()
            .collect()
    }

    /// The EHR ids the access evaluator's per-EHR decision binds: every
    /// root's and every EHR source's, and under a condition that probes the
    /// settings row only those no head predicate already decides.
    ///
    /// Under such a condition, a root linked to an EHR source has the source's
    /// id as its EHR id, so the source decides it; and a source with a linked
    /// root contributes only rows whose head the condition admits
    /// ([`super::access::on_head`]). A pinned condition keeps every one: it is
    /// an equality on a constant, which the planner reads as an index
    /// condition. No openEHR spec governs this: our own design (#5782).
    fn accessed_ehr_ids(&self) -> Vec<Expr> {
        let probes = self.ctx.ehr_access.pinned().is_none();
        // NOTE: our own design (#7607), the root rows of the one pinned EHR are the rows of that
        // EHR, which its `EHR` row's own condition holds to, so they carry no copy of it.
        let named = (!probes && !self.ehr_alias.is_empty())
            .then_some(self.named.root_alias.as_deref())
            .flatten();
        let roots = self
            .group_roots
            .iter()
            .filter(|root| !probes || !self.roots_linked_to_ehr.contains_key(*root))
            .filter(|root| named != Some(root.as_str()))
            .map(|root| col(root, Node::EhrId));
        let ehrs = self
            .ehr_alias
            .values()
            .filter(|alias| !probes || !self.roots_linked_to_ehr.values().any(|e| e == *alias))
            .map(|alias| col(alias, Ehr::Id));
        roots.chain(ehrs).collect()
    }

    /// The explicit `ehr_ids` scope on the EHR id `target`, when the query is
    /// scoped (`ehr_ids: List<UUID>`; the single-`ehr_id` REST case is the
    /// one-element set, and an empty set leaves the population gate in charge).
    ///
    /// The set is ONE array bind, read by every condition from the CTE that
    /// binds it once ([`Builder::named_owner`]), so a cohort of any size
    /// stays inside the 65535-parameter wire limit (`PostgreSQL` 18
    /// §Frontend/Backend Protocol, Bind, whose parameter count is an `int16`,
    /// <https://www.postgresql.org/docs/18/protocol-message-formats.html>).
    pub(super) fn ehr_ids_cond(&mut self, target: &Expr) -> Option<Expr> {
        if self.ctx.ehr_ids.is_empty() {
            return None;
        }
        self.named_owner(target)
    }

    /// Every [`Self::apply_ehr_scope`] condition a versioned-object root puts
    /// on its EHR id `target`, for a root no bound EHR alias covers.
    pub(super) fn root_scope_conds(&mut self, target: &Expr) -> Vec<Expr> {
        let gate = self.gates.on_ehr_id(target);
        [self.ehr_ids_cond(target), gate]
            .into_iter()
            .flatten()
            .collect()
    }

    /// The population gate of [`Self::gate_vo_root`] for the node `root`, as
    /// one `EXISTS` a left binding can carry; `None` on a query aimed at
    /// named EHRs ([`super::SqlCtx::population_gated`]).
    pub(super) fn population_cond(&mut self, root: &str) -> Option<Expr> {
        if !self.ctx.population_gated() {
            return None;
        }
        let alias = format!("qg{}", self.next_ctr());
        let queryable = self.yes();
        let mut sub = Query::select();
        sub.expr(Expr::val(1))
            .from_as(Ehr::Table, iden(alias.as_str()))
            .and_where(col(&alias, Ehr::Id).eq(col(root, Node::EhrId)))
            .and_where(col(&alias, Ehr::IsQueryable).eq(queryable))
            .and_where(col(&alias, Ehr::RestrictedAt).is_null())
            .and_where(research_objection_clear(&alias));
        Some(Expr::exists(sub))
    }

    /// The query-population gate. RM `EHR_STATUS.is_queryable`
    /// (`org.openehr.rm.ehr.ehr_status.adoc`): "True if this EHR should be
    /// included in population queries". Every EHR root of a population query,
    /// bare `EHR` sources (`ehr.id`) and VO roots (`node.ehr_id`) alike, is
    /// restricted to that set: an unscoped query and a population subset
    /// ([`super::EhrScopeKind::PopulationSubset`]). A query aimed at EHRs its caller
    /// named ([`super::EhrScopeKind::Named`]) is not gated.
    pub(super) fn apply_population_gate(&mut self) {
        if !self.ctx.population_gated() {
            return;
        }
        // One gate per join-connected component: a VO root linked to
        // an EHR alias (`node.ehr_id = e.id`) is covered by that alias's gate —
        // gating both would filter the same EHR twice.
        for root in self.unlinked_roots() {
            self.gate_vo_root(&root);
        }
        // An EHR source already has its `ehr` row in the FROM — filter its
        // promoted `is_queryable` column directly.
        let queryable = self.yes();
        for alias in self.ehr_alias.values() {
            self.q
                .and_where(col(alias, Ehr::IsQueryable).eq(queryable.clone()));
            self.q.and_where(research_objection_clear(alias));
        }
    }

    /// The EHR-scoped restriction mark on a population query.
    fn gate_ehr_marks(&mut self, alias: &str) {
        self.q.and_where(col(alias, Ehr::RestrictedAt).is_null());
        self.q.and_where(research_objection_clear(alias));
    }

    /// Gate an unlinked versioned-object root (no bound EHR alias covers it):
    /// join the owning `ehr` row on the node's `ehr_id` and filter the promoted
    /// [`is_queryable`](crate::db::iden::Ehr::IsQueryable) column. The flag is a
    /// scalar attribute of the current `EHR_STATUS` (RM ehr master04 §EHR Status,
    /// `EHR_STATUS.is_queryable` 1..1 Boolean), promoted onto the `ehr` row and
    /// kept in lockstep by the status write path, so the gate is a
    /// boolean-column filter over a PK join. No openEHR spec governs the join
    /// mechanics: our own storage design.
    fn gate_vo_root(&mut self, root: &str) {
        let alias = format!("qg{}", self.next_ctr());
        let queryable = self.yes();
        let link = col(&alias, Ehr::Id).eq(col(root, Node::EhrId));
        if let Some(walk) = self.newest.clone() {
            self.join_walked_ehr(&alias, &walk.version);
        } else if self.streaming {
            self.q
                .join_as(JoinType::Join, Ehr::Table, iden(alias.as_str()), link);
        } else {
            self.q.from_as(Ehr::Table, iden(alias.as_str()));
            self.q.and_where(link);
        }
        self.q
            .and_where(col(&alias, Ehr::IsQueryable).eq(queryable));
        self.gate_ehr_marks(&alias);
    }
}
