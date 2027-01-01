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
//! row with the head's column names, so one renderer judges both.
//!
//! The content of a version at an ordinal is an item of the `FROM` clause
//! ([`Read::content`]), read once for every condition of the statement. As a
//! subquery in the `WHERE` clause the planner puts it inside the probe of the
//! version table and charges it for each row it expects there, until a scan of
//! the whole table looks cheaper (#8755). No openEHR spec governs this: our own
//! design.

use std::borrow::Cow;

use sea_query::{Expr, ExprTrait as _, Query, SelectStatement};

use super::expr::{col, iden, name_of};
use crate::aql::ir::VersionScope;
use crate::db::iden::{VersionRow, VoHead};
use crate::storage::{stated_archetype, stated_episodes, stated_template};
use crate::versioning::lifecycle::state::DELETED;

/// The alias of the row a condition on the last content of a deleted object reads.
const STATED: &str = "access_stated";

/// The content of the version at the ordinal `$3` of the object `$2` in the tier
/// `$1`, or the last content before it, under the head's column names: a select list
/// and what follows it.
const CONTENT: &str = concat!(
    "c.vo_id, c.ehr_id, c.kind, c.tier, c.committed_at, \
     c.sys_version AS trunk_head_sys_version, ",
    stated_template!(),
    " AS template_id, ",
    stated_episodes!(),
    " AS episodes, ",
    stated_archetype!(),
    " AS root_archetype FROM version c WHERE c.tier = $1 AND c.vo_id = $2 \
     AND c.sys_version <= $3 AND c.body IS NOT NULL ORDER BY c.sys_version DESC LIMIT 1"
);

/// A content row to bind and its alias.
pub(super) type ContentRow = (Cow<'static, str>, SelectStatement);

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

    /// The row [`Self::judged`] and [`Self::stated`] read beside the head row `h`,
    /// with its alias, for the statement to bind; `None` where the head row
    /// answers. A version with no content at or before it has none, so it
    /// contributes no row.
    pub(super) fn content(&self, h: &str) -> Option<ContentRow> {
        match self {
            Self::Version(ordinal) => Some((content_alias(h), content_of(h, ordinal.clone()))),
            Self::Latest | Self::LatestOrDeleted => None,
        }
    }

    /// `judge`, a condition on what the content of an object states, on the version
    /// this reads of the object of the head row `h`.
    ///
    /// Of an object that is not deleted the latest version is judged beside the one at
    /// an ordinal, as a named read judges both.
    pub(super) fn judged(&self, h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
        match self {
            Self::Latest => judge(h),
            Self::LatestOrDeleted => of_latest(h, judge),
            Self::Version(_) => live(h).not().or(judge(h)).and(judge(&content_alias(h))),
        }
    }

    /// [`Self::judged`] by what the version itself states alone, as a SMART scope
    /// covers the compositions "of a given template" (SMART App Launch master08
    /// §Resource Scopes).
    pub(super) fn stated(&self, h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
        match self {
            Self::Version(_) => judge(&content_alias(h)),
            Self::Latest | Self::LatestOrDeleted => self.judged(h, judge),
        }
    }
}

/// The alias of the content row [`Read::content`] reads beside the head row `h`.
fn content_alias(h: &str) -> Cow<'static, str> {
    name_of(format_args!("{h}_stated"))
}

/// Whether the object of the head row `h` is not logically deleted.
fn live(h: &str) -> Expr {
    col(h, VoHead::LifecycleState).ne(super::literal::own(DELETED))
}

/// The content of the version of `h`'s object at the ordinal `sys_version`, or the
/// last one before it, under the head's column names; no row when there is none.
fn content_of(h: &str, sys_version: Expr) -> SelectStatement {
    let from = [col(h, VoHead::Tier), col(h, VoHead::VoId), sys_version];
    Query::select()
        .expr(Expr::cust_with_exprs(CONTENT, from))
        .to_owned()
}

/// `judge` on the latest version of the head row `h`, which may be deleted.
fn of_latest(h: &str, judge: &dyn Fn(&str) -> Expr) -> Expr {
    let mut last = Query::select();
    last.expr(Expr::val(1))
        .from_subquery(
            content_of(h, col(h, VoHead::TrunkHeadSysVersion)),
            iden(STATED),
        )
        .and_where(judge(STATED));
    Expr::cust_with_exprs(
        "CASE WHEN $1 THEN $2 ELSE $3 END",
        [live(h), judge(h), Expr::exists(last)],
    )
}
