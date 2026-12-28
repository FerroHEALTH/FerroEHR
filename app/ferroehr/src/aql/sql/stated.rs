// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access condition of a version a query reads that may not be the one its
//! object's head names, or whose object is deleted.
//!
//! The head row holds the commit time, the template, the root archetype, the origins
//! and the episodes of the latest version, and a logical delete leaves all but the
//! first empty (RM common master06 §Logical Deletion). A version is judged by what its
//! own content states and when it was committed, a deleted one by the content it
//! deleted. A condition is rendered over a
//! row with the head's column names, so one renderer judges both. No openEHR spec
//! governs this: our own design.

use sea_query::{Expr, ExprTrait as _};

use super::expr::col;
use crate::aql::ir::VersionScope;
use crate::db::iden::{VersionRow, VoHead};
use crate::storage::{stated_archetype, stated_episodes, stated_template};
use crate::versioning::lifecycle::state::DELETED;

/// The alias of the row [`EXISTS`] gives a condition.
const STATED: &str = "access_stated";

/// Whether the content of the version at the ordinal `$3` of the object `$2` in
/// the tier `$1`, or the last content before it, meets the condition `$4`, with the
/// commit time, the template, the root archetype and the episodes of that content.
const EXISTS: &str = concat!(
    "EXISTS (SELECT 1 FROM (SELECT c.vo_id, c.ehr_id, c.kind, c.tier, c.committed_at, \
     c.sys_version AS trunk_head_sys_version, ",
    stated_template!(),
    " AS template_id, ",
    stated_episodes!(),
    " AS episodes, ",
    stated_archetype!(),
    " AS root_archetype \
     FROM version c WHERE c.tier = $1 AND c.vo_id = $2 AND c.sys_version <= $3 \
     AND c.body IS NOT NULL ORDER BY c.sys_version DESC LIMIT 1) AS access_stated \
     WHERE $4)"
);

/// The version of a head row's object that a query reads.
#[derive(Debug, Clone)]
pub(super) enum Read {
    /// The latest one, through its content: one with none contributes no row.
    Latest,
    /// The latest one, also when it is a logical delete.
    LatestOrDeleted,
    /// The one at this ordinal.
    Version(Expr),
}

impl Read {
    /// What `scope` reads of the object of the version row `voa`; `deleted` says
    /// that the source answers a version with no content too.
    pub(super) fn of(scope: &VersionScope, voa: &str, deleted: bool) -> Self {
        match scope {
            VersionScope::Latest if deleted => Self::LatestOrDeleted,
            VersionScope::Latest => Self::Latest,
            // NOTE: QUERY master03 §Version predicate, `OfFolder` reads the version its row is
            // bound to, the parent's or the latest, so that row's own content is judged.
            VersionScope::All | VersionScope::Predicate(_) | VersionScope::OfFolder => {
                Self::Version(col(voa, VersionRow::SysVersion))
            }
        }
    }

    /// `judge`, a condition on what the content of an object states, on the version
    /// this reads of the object of the head row `h`.
    pub(super) fn judged(&self, h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
        match self {
            Self::Latest => judge(h),
            Self::LatestOrDeleted => of_latest(h, judge),
            Self::Version(ordinal) => of_version(h, ordinal.clone(), judge),
        }
    }

    /// [`Self::judged`] by what the version itself states alone, as a SMART scope
    /// covers the compositions "of a given template" (SMART App Launch master08
    /// §Resource Scopes).
    pub(super) fn stated(&self, h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
        match self {
            Self::Version(ordinal) => stated(h, ordinal.clone(), judge),
            Self::Latest | Self::LatestOrDeleted => self.judged(h, judge),
        }
    }
}

/// Whether the object of the head row `h` is not logically deleted.
fn live(h: &str) -> Expr {
    col(h, VoHead::LifecycleState).ne(Expr::val(DELETED))
}

/// `judge`, a condition on a head row, on the content of the version of `h`'s
/// object at the ordinal `sys_version`; a version with no content at or before it is
/// refused.
fn stated(h: &str, sys_version: Expr, judge: &dyn Fn(&str) -> Expr) -> Expr {
    Expr::cust_with_exprs(
        EXISTS,
        [
            col(h, VoHead::Tier),
            col(h, VoHead::VoId),
            sys_version,
            judge(STATED),
        ],
    )
}

/// `judge` on the latest version of the head row `h`, which may be deleted.
fn of_latest(h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
    Expr::cust_with_exprs(
        "CASE WHEN $1 THEN $2 ELSE $3 END",
        [
            live(h),
            judge(h),
            stated(h, col(h, VoHead::TrunkHeadSysVersion), judge),
        ],
    )
}

/// `judge` on the version of `h`'s object at the ordinal `sys_version`, and on the
/// latest version where the object is not deleted, as a named read judges both.
fn of_version(h: &str, sys_version: Expr, judge: &dyn Fn(&str) -> Expr) -> Expr {
    live(h)
        .not()
        .or(judge(h))
        .and(stated(h, sys_version, judge))
}
