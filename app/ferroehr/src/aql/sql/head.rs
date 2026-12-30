// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a version row reaches its object's head row and its node rows.
//!
//! A version whose content equals its predecessor's reads its predecessor's
//! node rows (`version.content_key`, #4415), so one node row belongs to every
//! version of an identical-content chain. Under `ALL_VERSIONS` and under a
//! version predicate every version the content key matches can be an answer
//! row, and the node rows join the version row on that key. Under `LATEST_VERSION` one
//! version answers, the head's, so the node rows join the head row on its own
//! copy of the key (`vo_head.trunk_head_content_key`, #4944): one head row
//! per object, and the version row is reached through the head's primary key.
//!
//! The node's, the head's and the version's `vo_id` are one equivalence class,
//! so the planner could probe the version by `vo_id` alone and reach a shared
//! row through every version of its chain; the migration that adds the key
//! declares the partitions' `vo_id` distinct count, so the exact path through
//! the head always costs less. No openEHR spec governs storage access paths:
//! our own design.

use sea_query::{Expr, ExprTrait as _, Func, IntoTableRef, JoinType, Query, SelectStatement};

use crate::aql::compared::Compared;
use crate::aql::error::AqlError;
use crate::aql::ir::{Source, VersionMetaPredicate, VersionScope};
use crate::db::iden::{VersionRow, VoHead};

use super::class::{Candidates, Side};
use super::coerce::coerce_rhs;
use super::expr::{binoper, col, iden};
use super::pair::{At, compare_paths};
use super::partner::by_class;
use super::stated::{ContentRow, Read};
use super::{Builder, ValueMode};

/// Where [`bind_head`] puts the head row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeadPlacement {
    /// A FROM item with its predicates in the WHERE clause: the flat shape
    /// and every subquery.
    From,
    /// A `JOIN` after the version row: the streaming shape.
    Join,
    /// Already joined ahead of the version row ([`Builder::stream_spine`]):
    /// only the predicates are added.
    Joined,
    /// Read by its key in an item of its own, as the version row is by the head's
    /// ([`Builder::walk_newest`]): only the gates are added. Each link stated again
    /// would divide the rows the planner expects of the page, until it sorts the
    /// store for it.
    Keyed,
}

/// The alias of the head row [`bind_head`] binds for `version_alias`.
pub(super) fn head_alias(version_alias: &str) -> std::borrow::Cow<'static, str> {
    super::expr::name_of(format_args!("{version_alias}_head"))
}

/// Binds the head row of the object `version_alias` belongs to into `q`, and
/// returns its alias.
///
/// The join carries the restriction gate: a restricted object contributes no
/// row to any result set, since GDPR Art. 18(2) leaves storage as the only
/// processing it admits (`docs/law/eu/gdpr/text.html`). Under
/// `LATEST_VERSION` it also pins the version row to the one the head names (RM common
/// `VERSIONED_OBJECT.latest_version`). The version row is reached through
/// `pk_version` with all three columns bound (#3453). No openEHR spec governs
/// restriction of processing or storage access paths: our own design.
pub(super) fn bind_head(
    q: &mut SelectStatement,
    version_alias: &str,
    read: &Read,
    gates: super::gates::Gates<'_>,
    placement: HeadPlacement,
) -> std::borrow::Cow<'static, str> {
    let h = head_alias(version_alias);
    let link = head_link(&h, version_alias, read);
    let condition = head_gates(&h, read, gates);
    let content = gates.content_beside(&h, read);
    match placement {
        HeadPlacement::Join => join_head(q, VoHead::Table, &h, (link, condition), content),
        HeadPlacement::From => {
            q.from_as(VoHead::Table, iden(&h));
            if let Some((alias, content)) = content {
                q.from_function(
                    Func::cust(iden("LATERAL")).arg(Expr::from(content)),
                    iden(&alias),
                );
            }
            q.and_where(link.and(condition));
        }
        HeadPlacement::Joined | HeadPlacement::Keyed => {
            join_content(q, content);
            q.and_where(if placement == HeadPlacement::Keyed {
                condition
            } else {
                link.and(condition)
            });
        }
    }
    h
}

/// [`bind_head`] in the streaming shape over `rows`, the head rows of the
/// EHRs the statement names, read once ([`Builder::named_table`], #7553).
pub(super) fn bind_named_head(
    q: &mut SelectStatement,
    version_alias: &str,
    read: &Read,
    gates: super::gates::Gates<'_>,
    rows: &str,
) {
    let h = head_alias(version_alias);
    let gates = gates.of_named_rows();
    let on = (
        head_link(&h, version_alias, read),
        head_gates(&h, read, gates),
    );
    join_head(q, iden(rows), &h, on, gates.content_beside(&h, read));
}

/// Joins the head row `h` of `table` by its link and its gates, `on`. Gates that
/// read `content` hold in the WHERE clause, since it follows the head row.
fn join_head(
    q: &mut SelectStatement,
    table: impl IntoTableRef,
    h: &str,
    (link, condition): (Expr, Expr),
    content: Option<ContentRow>,
) {
    if content.is_some() {
        q.join_as(JoinType::Join, table, iden(h), link);
        join_content(q, content);
        q.and_where(condition);
    } else {
        q.join_as(JoinType::Join, table, iden(h), link.and(condition));
    }
}

/// Joins the content row the gates of a head row read, if they read one.
fn join_content(q: &mut SelectStatement, content: Option<ContentRow>) {
    if let Some((alias, content)) = content {
        q.join_lateral(JoinType::Join, content, iden(&alias), Expr::val(true));
    }
}

/// What joins the head row `h` to the version row `version_alias` ([`bind_head`]).
fn head_link(h: &str, version_alias: &str, read: &Read) -> Expr {
    let link = col(h, VoHead::VoId).eq(col(version_alias, VersionRow::VoId));
    if matches!(read, Read::Version(_)) {
        return link;
    }
    link.and(col(version_alias, VersionRow::SysVersion).eq(col(h, VoHead::TrunkHeadSysVersion)))
}

/// What the head row `h` has to meet for its object to be served: no restriction
/// of processing, and every gate of the statement.
fn head_gates(h: &str, read: &Read, gates: super::gates::Gates<'_>) -> Expr {
    gates.on_head(h, read).into_iter().fold(
        col(h, VoHead::RestrictedAt).is_null(),
        sea_query::ExprTrait::and,
    )
}

/// The column a node row's `sys_version` joins for the version row `voa`
/// under `scope`: the head's content key under `LATEST_VERSION`, whose head
/// [`bind_head`] binds beside `voa`, and otherwise the version's own
/// `version.content_key` (#4415): its rows, or those of the version whose
/// content it equalled at commit.
pub(super) fn node_key(voa: &str, scope: &VersionScope) -> Expr {
    match scope {
        VersionScope::Latest => col(&head_alias(voa), VoHead::TrunkHeadContentKey),
        VersionScope::All | VersionScope::Predicate(_) | VersionScope::OfFolder => {
            col(voa, VersionRow::ContentKey)
        }
    }
}

/// The version row `voa` is the latest version of the object `vo_id` names, read
/// from its head row by primary key, under `LATEST_VERSION`; `None` under any
/// other scope, where every version sharing the tree is an answer row.
pub(super) fn trunk_head_version(scope: &VersionScope, voa: &str, vo_id: Expr) -> Option<Expr> {
    matches!(scope, VersionScope::Latest).then(|| is_trunk_head(voa, vo_id))
}

/// The version row `voa` is the latest version of the object `vo_id` names, read
/// from its head row by primary key.
pub(super) fn is_trunk_head(voa: &str, vo_id: Expr) -> Expr {
    let h = head_alias(&format!("{voa}_pin"));
    let mut sub = Query::select();
    sub.column((iden(&h), VoHead::TrunkHeadSysVersion))
        .from_as(VoHead::Table, iden(&h))
        .and_where(col(&h, VoHead::VoId).eq(vo_id));
    col(voa, VersionRow::SysVersion).eq(Expr::SubQuery(None, Box::new(sub.into())))
}

impl Builder<'_> {
    /// [`node_key`] of the version row `voa` under the scope of the source
    /// that opened it.
    pub(super) fn node_key_of(&self, voa: &str) -> Expr {
        // NOTE: every version alias is opened by an RM source (`vo_alias`) or a VERSION
        // (`version_vo`); the content-key join is right under every scope, so any other keeps it,
        // and so does an `OR` branch's, whose head row the statement does not bind.
        let scope = self.scope_of(voa).filter(|_| !self.branch_bound(voa));
        scope.map_or_else(
            || col(voa, VersionRow::ContentKey),
            |scope| node_key(voa, scope),
        )
    }

    /// Whether the version row `voa` is the latest version of its object: the
    /// source that opened it reads `LATEST_VERSION`.
    pub(super) fn reads_trunk_head(&self, voa: &str) -> bool {
        matches!(self.scope_of(voa), Some(VersionScope::Latest))
    }

    /// Whether `voa` is the version row an `OR` branch left-binds, all `NULL`
    /// where the branch did not match.
    pub(super) fn branch_bound(&self, voa: &str) -> bool {
        self.branch_roots.iter().any(|(_, version)| version == voa)
    }

    /// The scope of the source that opened the version row `voa`.
    fn scope_of(&self, voa: &str) -> Option<&VersionScope> {
        let opened = self.vo_alias.iter().chain(&self.version_vo);
        opened
            .filter(|(_, alias)| *alias == voa)
            .find_map(|(sid, _)| match self.ir.sources.get(*sid) {
                Some(Source::Rm(r)) => Some(&r.scope),
                Some(Source::Version(v)) => Some(&v.scope),
                _ => None,
            })
    }

    /// Binds the head row of the version row `voa` and the predicates its
    /// VERSION scope selects; `deleted` says that the source answers a version
    /// with no content too.
    pub(super) fn push_scope(
        &mut self,
        voa: &str,
        scope: &VersionScope,
        deleted: bool,
    ) -> Result<(), AqlError> {
        let read = Read::of(scope, voa, deleted);
        let placement = match (
            self.streaming,
            self.joined_heads.contains(&*head_alias(voa)),
        ) {
            (_, true) if self.newest.is_some() => HeadPlacement::Keyed,
            (_, true) => HeadPlacement::Joined,
            (true, false) => HeadPlacement::Join,
            (false, false) => HeadPlacement::From,
        };
        let named = (placement == HeadPlacement::Join && self.named.spine)
            .then(|| {
                self.named
                    .heads
                    .or_else(|| self.named_table(VoHead::Table, VoHead::EhrId, false, None))
            })
            .flatten();
        if let Some(rows) = named {
            bind_named_head(&mut self.q, voa, &read, self.gates, rows);
            if let VersionScope::Predicate(p) = scope {
                let test = self.version_test(voa, p)?;
                self.q.and_where(test);
            }
            return Ok(());
        }
        // LATEST_VERSION = the version added last, on the trunk or a branch
        // (QUERY master03 §Version predicate; RM common latest_version).
        // Which version `OfFolder` reads, the edge to the folder above says.
        bind_head(&mut self.q, voa, &read, self.gates, placement);
        // QUERY master03 §Standard predicate: the version predicate keeps
        // its operator, so a `time_committed` bound filters the versions by
        // their commit time like every other version attribute.
        if let VersionScope::Predicate(p) = scope {
            let test = self.version_test(voa, p)?;
            self.q.and_where(test);
        }
        Ok(())
    }

    /// Whether the version predicate `p` holds for the version row `voa`.
    ///
    /// # Errors
    /// [`AqlError`] for a field or a value that does not compare.
    pub(super) fn version_test(
        &mut self,
        voa: &str,
        p: &VersionMetaPredicate,
    ) -> Result<Expr, AqlError> {
        let value = match &p.value {
            Compared::Value(bind) => self.bind_value(bind)?,
            Compared::Path(other) => {
                let sides = (Side::of_field(p.field), Side::of_field(*other));
                return compare_paths(sides.0, p.op, sides.1, |at, mode| {
                    let field = match at {
                        At::Left => p.field,
                        At::Right => *other,
                    };
                    self.version_field(voa, field, mode)
                });
            }
        };
        let kind = p.field.coercion();
        if Candidates::of_field(p.field).incomparable() {
            return Ok(by_class(Vec::new()));
        }
        let value = coerce_rhs(value, kind)?;
        let field = self.version_field(voa, p.field, ValueMode::Value(kind))?;
        Ok(field.binary(binoper(p.op), value))
    }
}

/// Whether every class in `types` occurs only as the root (`num = 0`) of its
/// versioned object.
///
/// The EHR holds its `EHR_STATUS`, `EHR_ACCESS` and `COMPOSITION`s as separate
/// versioned objects (RM ehr master04 §The Parts of the EHR), and a
/// `COMPOSITION` holds only `CONTENT_ITEM`s (RM ehr master05), so none of the
/// three nests in a tree; a `FOLDER` nests in `FOLDER.folders` and is left out.
/// Storing the root at `num = 0` is our own design (`crate::storage::codec`).
pub(super) fn is_root_only(types: &crate::aql::ir::TypeSet) -> bool {
    !types.is_empty()
        && types
            .names()
            .iter()
            .all(|t| matches!(t.as_str(), "COMPOSITION" | "EHR_STATUS" | "EHR_ACCESS"))
}
