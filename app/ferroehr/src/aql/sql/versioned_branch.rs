// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operand of an `OR` branch that is a versioned object of its own, bound
//! with its version row (QUERY master03 §Containment). No openEHR spec governs the
//! join mechanics: our own design.

use sea_query::{Expr, ExprTrait as _, Query};

use crate::aql::compared::{Compared, PredicatePath};
use crate::aql::error::AqlError;
use crate::aql::ir::{Contained, NodeConstraint, RmSource, VersionScope};
use crate::db::iden::{Ehr, Node, VersionRow};

use super::expr::{col, hot};
use super::from::{BoundTable, EdgeKind, ExistsAnchor, classify_edge, folder_in_folder};
use super::head::trunk_head_version;
use super::{Builder, VoGroup};

impl Builder<'_> {
    /// Left-binds an `OR` branch operand `sid` that is a node of a versioned
    /// object of its own, and returns the group its nested containment binds
    /// under.
    ///
    /// The binding admits exactly the nodes the branch's containment filter
    /// admits under `anchor` ([`Self::anchor_correlation`]). A logically deleted
    /// version has no node rows (RM common master06 §Logical Deletion), so it
    /// binds nothing. Outside an EHR the binding carries the root gates of
    /// [`Self::apply_ehr_scope`] and [`Self::apply_population_gate`] itself. The
    /// node's version row is bound beside it, so the `uid` synthesizes as for a
    /// joined root, and a row where the branch did not match carries `NULL` in
    /// both.
    ///
    /// # Errors
    /// The condition lowerings.
    pub(super) fn bind_versioned_branch(
        &mut self,
        anchor: &ExistsAnchor,
        sid: usize,
        r: &RmSource,
        siblings: &[Expr],
        contained: Option<&Contained>,
        ehr: Option<&str>,
    ) -> Result<VoGroup, AqlError> {
        let siblings = siblings.to_vec();
        let node = self.left_bind_rows(BoundTable::Node, |b, inner| {
            let mut on = vec![hot(inner, Node::Tier)];
            if let Some(e) = ehr {
                on.push(col(inner, Node::EhrId).eq(col(e, Ehr::Id)));
            }
            let mut scope = Query::select();
            scope.expr(Expr::val(1));
            b.anchor_correlation(&mut scope, anchor, inner, &r.rm_type, &r.scope)?;
            let own = b.rm_conds(inner, r)?;
            if r.constraint.any(&reads_version_row) {
                // Only the subquery sees the version row.
                for cond in own {
                    scope.and_where(cond);
                }
            } else {
                on.extend(own);
            }
            on.push(Expr::exists(scope));
            on.extend(siblings);
            let below = ExistsAnchor::Vo(inner.to_owned(), r.rm_type.clone());
            on.extend(b.nested_condition(&below, contained)?);
            if ehr.is_none() {
                on.extend(b.root_scope_conds(&col(inner, Node::EhrId)));
                on.extend(b.population_cond(inner));
            }
            Ok(on)
        })?;
        // The node is the scope's: under LATEST_VERSION the head's version is
        // its one version row, and every version sharing its tree otherwise.
        let vo = self.left_bind_rows(BoundTable::Version, |b, inner| {
            let version = trunk_head_version(&r.scope, inner, col(&node, Node::VoId))
                .unwrap_or_else(|| {
                    col(inner, VersionRow::ContentKey).eq(col(&node, Node::SysVersion))
                });
            let mut on = vec![
                hot(inner, VersionRow::Tier),
                col(inner, VersionRow::VoId).eq(col(&node, Node::VoId)),
                version,
            ];
            // Versions of one content may differ in their origin, so an earlier one is
            // judged itself.
            if !matches!(r.scope, VersionScope::Latest) {
                let mut head = Query::select();
                head.expr(Expr::val(1));
                b.bind_branch_scope(&mut head, inner, &r.scope, false)?;
                on.push(Expr::exists(head));
            }
            // The node of a FOLDER in a FOLDER is the one of every version that shares it.
            if matches!(r.scope, VersionScope::OfFolder)
                && let ExistsAnchor::Vo(parent, types) = anchor
                && classify_edge(types, &r.rm_type)? == EdgeKind::FolderChild
            {
                let bound = b.node_alias.iter().find(|(_, alias)| *alias == parent);
                let above = bound.and_then(|(sid, _)| b.vo_alias.get(sid));
                let above = above.map(String::as_str);
                on.push(folder_in_folder((&node, inner), (parent, above), &r.scope));
            }
            // Versions of one content share the node, so what the predicate asks of the
            // version row is asked of the one bound too.
            if r.constraint.any(&reads_version_row) {
                b.hold_branch_version(&node, &r.rm_type, inner);
                on.extend(b.source_conds(&node, r)?);
                b.branch_versions.remove(&node);
            }
            Ok(on)
        })?;
        self.node_alias.insert(sid, node.clone());
        self.vo_alias.insert(sid, vo.clone());
        self.branch_roots.push((node.clone(), vo.clone()));
        Ok(VoGroup {
            node,
            vo,
            types: r.rm_type.clone(),
        })
    }
}

/// Whether a predicate of `c` itself reads what the version row holds of its
/// object's root: the `uid`, or the template of the `archetype_details`.
fn reads_version_row(c: &NodeConstraint) -> bool {
    let of_row = |path: &PredicatePath| {
        path.names
            .first()
            .is_some_and(|name| matches!(name.as_str(), "uid" | "archetype_details"))
    };
    c.standard
        .iter()
        .any(|sp| of_row(&sp.path) || matches!(&sp.value, Compared::Path(other) if of_row(other)))
}
