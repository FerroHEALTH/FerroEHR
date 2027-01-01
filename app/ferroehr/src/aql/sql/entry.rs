// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of a streaming statement through the content it contains (#7543,
//! #7554).
//!
//! A streaming statement reads the versions of the EHRs it names, and a source
//! its root contains is a `LATERAL` over the root's subtree: one probe of every
//! node of every version, of which few have the contained type. The entry reads
//! instead the node rows of those EHRs that have the type and archetype, through
//! `idx_node_hot_ehr_entry`, one item row per row, and leads the spine with them:
//! the version of each row is reached by its key, and the contained source binds
//! that one row by its number. A version that holds no such row is never read.
//! The item is a materialized CTE, so it is read once: a generic plan would
//! otherwise probe it once for every version of the EHR.
//!
//! Within named EHRs the item keeps every row the source binds, since it states the source's own
//! type and archetype conditions on the same rows, and adds none, since the
//! source keeps all of its own conditions. The archetype's parts are keys of
//! `idx_node_hot_ehr_entry`, so within named EHRs the range holds the EHR's
//! rows of the archetype alone, read index-only (#7553). Each row's subtree is
//! then read in one range of `node_hot_pkey`, and the source and every step
//! below it bind from those rows in memory ([`Builder::subtree`]).
//!
//! A clinical statement over the population that streams toward its LIMIT
//! reads the source's rows themselves: the item is those rows, unfenced, and the source
//! binds them with no `LATERAL` of its own. The planner then takes the rows of a
//! rare type first, by a skip scan of `idx_node_hot_ehr_entry` over the EHRs,
//! and probes the rows of a common type from the versions it walks
//! (PostgreSQL 18, "Multicolumn Indexes"). No openEHR spec governs access
//! paths: our own design.

use sea_query::{Asterisk, Expr, ExprTrait as _, Query};

use crate::aql::error::AqlError;
use crate::aql::ir::{QueryDomain, RmSource, Source, TypeSet, VersionScope};
use crate::db::iden::{NODE_EHR_TYPE_UNINDEXED, Node, VersionRow, VoHead};

use super::Builder;
use super::anchor::{RangeEntry, ValueAnchor};
use super::expr::{cast, col, hot, iden, type_cond};
use super::newest;
use super::one_ehr::pinned_ehr;
use super::stream::StreamPlan;

/// The names of the CTEs of named EHRs' rows, in the order a statement
/// writes them: one for the ids, then one per relation it reads once.
const ROWS: [&str; 8] = [
    "ehr_rows_0",
    "ehr_rows_1",
    "ehr_rows_2",
    "ehr_rows_3",
    "ehr_rows_4",
    "ehr_rows_5",
    "ehr_rows_6",
    "ehr_rows_7",
];

/// The columns of `idx_node_hot_ehr_entry` a root row the page reads after
/// its sort carries ([`super::late`]).
const ROOT_KEYS: [Node; 12] = [
    Node::EhrId,
    Node::RmType,
    Node::ArchEntity,
    Node::ArchMajor,
    Node::ArchConcept,
    Node::Archetype,
    Node::Tier,
    Node::VoId,
    Node::SysVersion,
    Node::Num,
    Node::NumCap,
    Node::ContextStart,
];

/// A subtree's rows, each whole row `$1`, as one array in document order,
/// `$2` ([`Builder::subtree`]).
pub(super) const SUBTREE_AGG: &str = "array_agg($1 ORDER BY $2)";

/// The one column of a subtree's array ([`Builder::subtree`]).
pub(super) const SUBTREE_ROWS: &str = "t";

/// The CTE that binds the ids of the EHRs a statement names, once.
const PIN: &str = "ehr_pin";

/// The one column of [`PIN`].
const PIN_IDS: &str = "ids";

/// The pinned EHR's id, read from [`PIN`]'s [`PIN_IDS`].
const READ_ID: &str = r#"(SELECT "ids" FROM "ehr_pin")"#;

/// The condition that a key, `$1`, is one of the scope's ids, read from
/// [`PIN`] as an array.
const READ_IDS: &str = r#"$1 = ANY(CAST((SELECT "ids" FROM "ehr_pin") AS uuid[]))"#;

/// The rows of the EHRs a statement names that it reads once each, as
/// materialized CTEs ([`Builder::named_table`]).
#[derive(Debug, Default)]
pub(super) struct Named {
    /// The CTEs, in the order the statement names them.
    pub(super) ctes: Vec<sea_query::CommonTableExpression>,
    /// Whether the spine reads its version rows from one, its heads and roots
    /// then joined the same way.
    pub(super) spine: bool,
    /// Whether [`PIN`] binds the named ids.
    pub(super) pinned: bool,
    /// The CTE of the version rows the spine reads, when it reads one.
    pub(super) versions: Option<&'static str>,
    /// The CTE of the latest versions the spine reads in place of the version
    /// rows, when it reads one ([`Builder::named_trunk_heads`]).
    pub(super) heads: Option<&'static str>,
    /// The CTE of the root node rows the spine joins, when it joins one.
    pub(super) roots: Option<&'static str>,
    /// The alias of the root that reads [`Self::roots`].
    pub(super) root_alias: Option<String>,
    /// The node aliases bound inside the subtree of the entry's row, each
    /// with the alias of the array that holds that subtree's rows
    /// ([`Builder::subtree`]).
    pub(super) subtrees: std::collections::BTreeMap<String, String>,
    /// The version and root rows the page reads after its sort, when the
    /// spine sorts the heads ([`super::late`]).
    pub(super) late: Option<super::late::Late>,
}

/// The entry of a streaming statement: the contained source whose node rows
/// its item names, one item row per row.
#[derive(Debug)]
pub(super) struct Entry {
    /// The contained source.
    source: usize,
    /// The item's alias.
    alias: String,
    /// Whether the item holds the source's whole rows, which the source binds
    /// in place of a `LATERAL` of its own.
    rows: bool,
    /// Whether the source is the root, whose archetype the item states and
    /// whose node row the statement then reads no other way.
    root: bool,
}

impl Entry {
    /// The bound of the contained source `sid`'s `LATERAL`, whose rows are
    /// `inner`, to the one node row the item names, when the item names that
    /// source's rows.
    pub(super) fn bound(&self, sid: usize, inner: &str) -> Option<Expr> {
        (self.source == sid && !self.rows)
            .then(|| col(inner, Node::Num).eq(col(&self.alias, Node::Num)))
    }

    /// The alias of the item when it names the node rows of named EHRs and
    /// the contained source `sid` binds them: the item then carries each
    /// row's subtree interval ([`Builder::subtree`]).
    pub(super) fn subtree_of(&self, sid: usize) -> Option<&str> {
        (self.source == sid && self.named()).then_some(self.alias.as_str())
    }

    /// Whether the item names the rows of named EHRs, a materialized CTE,
    /// rather than the population's rows.
    pub(super) fn named(&self) -> bool {
        !self.rows && !self.root
    }

    /// Whether the item states the root's archetype ([`Builder::root_entry`]).
    pub(super) const fn root(&self) -> bool {
        self.root
    }

    /// The alias of the item when it holds the whole rows of the contained
    /// source `sid`.
    pub(super) fn rows_of(&self, sid: usize) -> Option<&str> {
        (self.source == sid && self.rows).then_some(self.alias.as_str())
    }
}

impl Builder<'_> {
    /// Emits the spine `v` of `plan` over the root `root` behind what leads it: the
    /// walk of the start times ([`newest`]), the value anchors, or the entry, which
    /// it returns.
    ///
    /// # Errors
    /// [`AqlError`] from the lowering of the anchors, the entry and the walk.
    pub(super) fn lead_spine(
        &mut self,
        plan: &StreamPlan,
        root: &RmSource,
        v: &str,
    ) -> Result<Option<Entry>, AqlError> {
        if newest::walked(self.ir, self.ctx, plan) {
            self.walk_newest((format!("n{}", plan.root()), root), v)?;
            return Ok(None);
        }
        // NOTE: our own design (#8876), a uid names one version, so the statement reads that row by
        // its key and names no other row of the EHR.
        if let Some(filter) = &self.ir.filter
            && let Some(object) = self.one_object(v, filter)?
        {
            self.q.from_as(VersionRow::Table, iden(v)).and_where(object);
            return Ok(None);
        }
        let anchors = self.value_anchors()?;
        let entry = if anchors.is_empty() {
            self.entry(plan, v)?
        } else {
            None
        };
        let (heads, late) = self.spine_reads(plan, root, v, &anchors, entry.as_ref());
        Ok(self.stream_spine(v, &root.scope, anchors, entry, heads, late))
    }

    /// The entry of the streaming `plan` over the version alias `v`, or `None`
    /// when the statement neither names an EHR nor streams over the population,
    /// or contains no source the index serves.
    ///
    /// The source is the first contained one, in pre-order, that carries an
    /// archetype, or else the first with a type: every type it binds must be one
    /// the index holds, which the literal type condition proves in a generic
    /// plan (PostgreSQL 18, "Partial Indexes").
    ///
    /// # Errors
    /// [`AqlError`] from the source's type and archetype condition lowering.
    pub(super) fn entry(
        &mut self,
        plan: &StreamPlan,
        v: &str,
    ) -> Result<Option<(Entry, ValueAnchor)>, AqlError> {
        let indexed = |r: &RmSource| ehr_type_indexed(&r.rm_type);
        let candidates: Vec<(usize, RmSource)> = plan
            .contained()
            .iter()
            .filter_map(|(sid, _)| match self.ir.sources.get(*sid) {
                Some(Source::Rm(r)) if indexed(r) => Some((*sid, r.clone())),
                _ => None,
            })
            .collect();
        let Some((source, r)) = candidates
            .iter()
            .find(|(_, r)| r.constraint.archetype.is_some())
            .or_else(|| candidates.first())
            .cloned()
        else {
            return self.root_entry(plan, v);
        };
        let alias = format!("ea{}", self.next_ctr());
        let node = format!("{alias}_n");
        let owned = self.entry_ehrs(&node);
        let population = owned.is_none()
            && self.range_entry == RangeEntry::Leading
            && self.ir.domain == QueryDomain::Clinical;
        if owned.is_none() && !population {
            return Ok(None);
        }
        let mut select = Query::select();
        if population {
            select.column((iden(node.as_str()), Asterisk));
        } else {
            select
                .column((iden(node.as_str()), Node::VoId))
                .column((iden(node.as_str()), Node::SysVersion))
                .column((iden(node.as_str()), Node::Num))
                .column((iden(node.as_str()), Node::NumCap))
                .offset(0);
        }
        select
            .from_as(Node::Table, iden(node.as_str()))
            .and_where(hot(&node, Node::Tier));
        if let Some(owned) = owned {
            select.and_where(owned);
        }
        // The rows of a population are the source's own, which states these on them
        // itself (`Builder::bind_entry_rows`); twice, each row is tested twice.
        if !population {
            if let Some(cond) = type_cond(&node, &r.rm_type)? {
                select.and_where(cond);
            }
            if let Some(archetype) = &r.constraint.archetype {
                select.and_where(self.archetype_cond(&node, archetype)?);
            }
            let Some(rows) = self.materialized(select) else {
                return Ok(None);
            };
            select = Query::select();
            select.column(Asterisk).from(rows);
        }
        let key = self.node_key_of(v);
        Ok(Some((
            Entry {
                source,
                alias: alias.clone(),
                rows: population,
                root: false,
            },
            ValueAnchor::new(alias, v.to_owned(), key, select),
        )))
    }

    /// The entry of a clinical statement over the population that streams
    /// toward its LIMIT and contains no source the index serves, through its
    /// `LATEST_VERSION` root's archetype when no other condition and no path
    /// reads the root's node row (#7554).
    ///
    /// The item is the keys of the root rows of the archetype, read from
    /// `idx_node_hot_ehr_entry` alone, by a skip scan over the EHRs, and leads
    /// the spine through the head rows whose content they are; it states the
    /// root's type and archetype conditions, so the root binds no row.
    ///
    /// # Errors
    /// [`AqlError`] from the root's type and archetype condition lowerings.
    fn root_entry(
        &mut self,
        plan: &StreamPlan,
        v: &str,
    ) -> Result<Option<(Entry, ValueAnchor)>, AqlError> {
        let source = plan.root();
        let Some(Source::Rm(r)) = self.ir.sources.get(source) else {
            return Ok(None);
        };
        if r.constraint.archetype.is_none() {
            return Ok(None);
        }
        let r = r.clone();
        let Some(archetype) = &r.constraint.archetype else {
            return Ok(None);
        };
        if self.range_entry != RangeEntry::Leading
            || self.ir.domain != QueryDomain::Clinical
            || !self.ctx.ehr_ids.is_empty()
            || !matches!(r.scope, VersionScope::Latest)
            || r.constraint.asks_beyond_archetype()
            || !ehr_type_indexed(&r.rm_type)
            || plan.reads_root(self.ir)
        {
            return Ok(None);
        }
        let alias = format!("ea{}", self.next_ctr());
        let node = format!("{alias}_n");
        let mut select = Query::select();
        select
            .column((iden(node.as_str()), Node::VoId))
            .column((iden(node.as_str()), Node::SysVersion))
            .from_as(Node::Table, iden(node.as_str()))
            .and_where(hot(&node, Node::Tier))
            .and_where(col(&node, Node::Num).eq(Expr::val(0)));
        if let Some(cond) = type_cond(&node, &r.rm_type)? {
            select.and_where(cond);
        }
        select.and_where(self.archetype_cond(&node, archetype)?);
        let key = self.node_key_of(v);
        Ok(Some((
            Entry {
                source,
                alias: alias.clone(),
                rows: false,
                root: true,
            },
            ValueAnchor::new(alias, v.to_owned(), key, select),
        )))
    }

    /// The condition that a row of `node` belongs to an EHR the statement
    /// names: the `ehr_ids` scope, or the one EHR its text pins, or `None`.
    fn entry_ehrs(&mut self, node: &str) -> Option<Expr> {
        self.named_owner(&col(node, Node::EhrId))
    }

    /// The condition that the EHR id `owner` is one the statement names: the
    /// `ehr_ids` scope, or the one EHR its text pins, or `None`.
    ///
    /// The ids are bound once, in the CTE [`PIN`] every reader names, so a
    /// statement that reads several relations of the EHRs binds them once:
    /// the scope as one `uuid[]`, the pinned EHR as one `uuid`.
    pub(super) fn named_owner(&mut self, owner: &Expr) -> Option<Expr> {
        let scoped = !self.ctx.ehr_ids.is_empty();
        if !self.named.pinned {
            let ids = if scoped {
                let ids: Vec<uuid::Uuid> = self.ctx.ehr_ids.iter().map(|id| id.0).collect();
                Expr::val(ids)
            } else {
                let pinned = pinned_ehr(self.ir, self.params)?;
                // NOTE: our own design (#7543), an id that is no UUID names no EHR, so the
                // statement answers nothing whatever its entry, and keeps its spine.
                let id = pinned.parse::<uuid::Uuid>().ok()?;
                cast(Expr::val(id.to_string()), "uuid")
            };
            let mut row = Query::select();
            row.expr_as(ids, iden(PIN_IDS));
            let mut cte = sea_query::CommonTableExpression::new();
            cte.query(row).table_name(iden(PIN));
            self.named.ctes.push(cte);
            self.named.pinned = true;
        }
        // NOTE: our own design (#7553), the reader is a constant text, so a statement that
        // names the ids several times builds no subquery per reader.
        Some(if scoped {
            Expr::cust_with_exprs(READ_IDS, [owner.clone()])
        } else {
            owner.clone().eq(Expr::cust(READ_ID))
        })
    }

    /// The name of a CTE of the rows of `table` whose `ehr_id` the statement
    /// names, materialized so it is read once whatever the join reads it: the
    /// head rows, or the root node rows of `root`'s types, of the EHRs a
    /// streaming statement names, which it joins by key in place of one probe
    /// per version (#7553). Root rows the page reads after its sort carry
    /// only the columns of `idx_node_hot_ehr_entry`, so they are read
    /// index-only ([`super::late`], #7713). `None` when it names no EHR.
    pub(super) fn named_table(
        &mut self,
        table: impl sea_query::IntoIden + Copy,
        owner: impl sea_query::IntoIden + Copy,
        partitioned: bool,
        root: Option<&TypeSet>,
    ) -> Option<&'static str> {
        let alias = "named";
        let cond = self.named_owner(&col(alias, owner))?;
        let mut rows = Query::select();
        match (root, &self.named.late) {
            (Some(_), Some(_)) => rows.columns(ROOT_KEYS.map(|key| (iden(alias), key))),
            _ => rows.column((iden(alias), Asterisk)),
        };
        rows.from_as(table, iden(alias)).and_where(cond);
        if partitioned {
            rows.and_where(hot(alias, Node::Tier));
        }
        if let Some(types) = root {
            // NOTE: our own design (#7553), only an RM type literal proves `idx_node_hot_ehr_entry`'s
            // partial predicate; a root with none keeps its probe per version.
            let Ok(Some(of_type)) = type_cond(alias, types) else {
                return None;
            };
            rows.and_where(col(alias, Node::Num).eq(Expr::val(0)))
                .and_where(of_type);
        }
        self.materialized(rows)
    }

    /// The name of a CTE of the head rows of the hot objects of the EHRs the
    /// statement names, each also under the names of its latest version's
    /// row's `sys_version` and `content_key`, so the spine reads it as the
    /// latest version and joins it as its own head (#7707).
    ///
    /// A head holds its latest version's kind, owner, tier and lifecycle state
    /// (`vo_head`, `head_upsert`), which is all a count of `LATEST_VERSION`
    /// root objects reads of the version row. `None` when it names no EHR.
    pub(super) fn named_trunk_heads(&mut self) -> Option<&'static str> {
        let alias = "named";
        let cond = self.named_owner(&col(alias, VoHead::EhrId))?;
        let mut rows = Query::select();
        rows.column((iden(alias), Asterisk))
            .expr_as(
                col(alias, VoHead::TrunkHeadSysVersion),
                VersionRow::SysVersion,
            )
            .expr_as(
                col(alias, VoHead::TrunkHeadContentKey),
                VersionRow::ContentKey,
            )
            .from_as(VoHead::Table, iden(alias))
            .and_where(cond)
            .and_where(hot(alias, VoHead::Tier));
        let rows = self.materialized(rows)?;
        self.named.heads = Some(rows);
        Some(rows)
    }

    /// Joins the node rows of the subtree of each row of the entry's item
    /// `item`, as one array per row, and returns the array's alias: the
    /// source the item names and every step below it then read their rows
    /// from it in memory, one range of `node_hot_pkey` a row where each step
    /// would probe the index again (#7553).
    pub(super) fn subtree(&mut self, item: &str) -> String {
        let alias = format!("{item}_t");
        let d = format!("{alias}_d");
        let mut rows = Query::select();
        rows.expr_as(
            Expr::cust_with_exprs(
                SUBTREE_AGG,
                [Expr::col(iden(d.as_str())), col(&d, Node::Num)],
            ),
            iden(SUBTREE_ROWS),
        )
        .from_as(Node::Table, iden(d.as_str()))
        .and_where(hot(&d, Node::Tier))
        .and_where(col(&d, Node::VoId).eq(col(item, Node::VoId)))
        .and_where(col(&d, Node::SysVersion).eq(col(item, Node::SysVersion)))
        .and_where(col(&d, Node::Num).gte(col(item, Node::Num)))
        .and_where(col(&d, Node::Num).lte(col(item, Node::NumCap)));
        self.q.join_lateral(
            sea_query::JoinType::Join,
            rows,
            iden(alias.as_str()),
            Expr::val(true),
        );
        alias
    }

    /// Names `rows` as a materialized CTE of the statement and returns its
    /// name: PostgreSQL reads it once and a join rescans its rows in memory.
    ///
    /// `None` past the [`ROWS`] names, which no statement reaches: the
    /// statement then reads the table itself.
    fn materialized(&mut self, rows: sea_query::SelectStatement) -> Option<&'static str> {
        let name = *ROWS.get(self.named.ctes.len())?;
        let mut cte = sea_query::CommonTableExpression::new();
        cte.query(rows).table_name(name).materialized(true);
        self.named.ctes.push(cte);
        Some(name)
    }
}

/// Whether `types` names rows `idx_node_hot_ehr_entry` holds: at least one type,
/// and none the index leaves out.
pub(super) fn ehr_type_indexed(types: &TypeSet) -> bool {
    !types.is_empty()
        && types
            .names()
            .iter()
            .all(|t| !NODE_EHR_TYPE_UNINDEXED.contains(&t.as_str()))
}
