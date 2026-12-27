// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The anchors of a WHERE clause: the entry an index gives a filter on a
//! value.
//!
//! A path binding is a correlated subquery evaluated per outer row (#4437,
//! #6022). An anchor is the condition a top-level conjunct implies, stated as a
//! FROM item the planner can start from: the versions some node row of which,
//! under the leaf step's own predicate, carries a value the conjunct keeps.
//! Five leaves have one:
//!
//! - a text leaf of an `ELEMENT` value under `=` or `matches` over a list of
//!   strings, by its search text (`ext.node_search_text`,
//!   `idx_node_hot_value_search`), and on the `value` member a text in plain
//!   decimal form also by the number of an ordinal or a scale
//!   (`ext.node_number`, `idx_node_hot_value_number`, #6090) and a date by the
//!   texts it may be stored as; a text that may be a time has no anchor
//!   (`super::instants`);
//! - the code of an `ELEMENT` value under `=` or `matches` over a list of
//!   strings, the `defining_code` of a coded text or of an ordinal's symbol,
//!   by `ext.node_code` (`idx_node_hot_value_code`);
//! - the `time` of an event and the `origin` of a history under `=`, `<`,
//!   `<=`, `>` or `>=`, by `node.event_time`, which the node insert fills
//!   with the value the comparison reads (`idx_node_hot_event_time`);
//! - the `magnitude` of an `ELEMENT` value under `<`, `<=`, `>` or `>=`, by
//!   `ext.node_magnitude` (`idx_node_hot_value_magnitude`);
//! - the `relationships/target/id/value` of a party root under `=` or
//!   `matches` over a list of strings, in a demographic query that reads the
//!   latest version, by the open rows of `party_relationship_target`
//!   (`uq_party_relationship_target_open`), which hold the party each trunk
//!   head's relationships name (#6090).
//!
//! In the party store a `LIKE` of an `ELEMENT`'s text has an anchor too, alone or
//! in an `OR` whose every arm an index serves (`super::grams`).
//!
//! In a clinical statement that streams over the population, a top-level
//! `EXISTS` of a path whose last node step binds types `idx_node_hot_ehr_entry`
//! holds has one too: the versions holding a row of that type (#7554).
//!
//! The conjunct itself stays in the statement and each anchor reads the
//! value the conjunct reads, so an anchor removes work and no row. A conjunct
//! under any other `OR` or a `NOT` implies nothing on its own and gets none.
//!
//! A `matches` over a value list holds when the leaf equals one of its
//! members (QUERY master03 §matches), so its anchor is the equality anchor
//! with the members as a list, and only when every member could anchor an
//! equality on its own. An equality keeps few rows, so its anchor always
//! applies. A range may keep
//! most of the store, and how its anchor enters depends on the statement
//! ([`RangeEntry`]). The comparisons of one leaf bind one node row, so they
//! share one anchor: a window `>= $from AND < $to` reads the rows inside it.
//!
//! A FROM item rather than an `EXISTS`: PostgreSQL pulls an `EXISTS` up into
//! a semi-join it orders freely only while the FROM list stays within
//! `join_collapse_limit`, eight items, which a projection of a few path
//! steps exceeds, and joins it last beyond that (PostgreSQL 18, "Controlling
//! the Planner with Explicit JOIN Clauses"). No openEHR spec governs access
//! paths: our own design.

use sea_query::{ArrayType, Expr, ExprTrait, JoinType, Query, SelectStatement, Value};

use openehr_query::lexer::CompOp;

use crate::aql::error::AqlError;
use crate::aql::ir::{
    self, Bind, Coercion, FragmentStep, LeafPath, ParamValue, QueryDomain, TypedLit,
};
use crate::db::iden::{Node, RelationshipTarget, VersionRow, VoHead};

use super::Builder;
use super::anchorable::Anchorable;
use super::class::{TemporalKinds, reading};
use super::expr::{binoper, call, col, derived_col, hot, iden};

/// The RM type of the one structure node that carries a `value`, as a SQL
/// LITERAL: the value indexes are partial on it, and a partial index serves a
/// statement only when the statement proves its predicate, which a bound
/// parameter in a generic plan cannot (PostgreSQL 18, "Partial Indexes").
pub(super) const ELEMENT_LITERAL: &str = "'ELEMENT'";

/// How the anchor of a range comparison enters a statement.
///
/// No openEHR spec governs access paths: our own design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RangeEntry {
    /// The flat shape: the anchor is one more FROM item, the first row of
    /// each version the range keeps, which the planner places by its
    /// estimate of the range.
    ///
    /// The first-row form has no `DISTINCT`, so the planner pulls it up into a
    /// node row it can probe per version through `node_hot_pkey` (#6243). An
    /// anchor whose leaf the SELECT already binds is tied to that row;
    /// otherwise the check for an earlier row is correlated to the leaf's
    /// source row, so it runs only for the rows the containment keeps (#6249).
    #[default]
    Free,
    /// A population statement that streams toward its LIMIT: one anchor
    /// leads the spine as the first row of each version the range keeps, so
    /// the statement reads the index until the LIMIT and never the whole
    /// range.
    Leading,
    /// A statement that reads the versions of the EHRs it names: those
    /// versions are its entry, and a range over the store is none.
    Off,
}

/// What a range comparison reads of a node row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ranged {
    /// `event_time` of an event row.
    EventTime,
    /// `event_time` of a history row, its origin.
    Origin,
    /// `ext.node_magnitude` of an `ELEMENT` row.
    Magnitude,
}

impl Ranged {
    /// The RM types of the rows that carry the value, as SQL literals.
    const fn literals(self) -> &'static str {
        match self {
            Self::EventTime => "'INTERVAL_EVENT', 'POINT_EVENT'",
            Self::Origin => "'HISTORY'",
            Self::Magnitude => ELEMENT_LITERAL,
        }
    }

    /// Whether a step that binds `types` binds only rows that carry the
    /// value, or, for a magnitude, can bind an `ELEMENT`.
    pub(super) fn binds(self, types: &ir::TypeSet) -> bool {
        let only = |timed: &[&str]| {
            !types.is_empty() && types.names().iter().all(|t| timed.contains(&t.as_str()))
        };
        match self {
            Self::EventTime => only(&["INTERVAL_EVENT", "POINT_EVENT"]),
            Self::Origin => only(&["HISTORY"]),
            Self::Magnitude => types.contains("ELEMENT"),
        }
    }

    /// The value of the row `node`.
    fn read(self, node: &str) -> Expr {
        match self {
            Self::EventTime | Self::Origin => col(node, Node::EventTime),
            // NOTE: crate::storage::shared::UNSHARED, `value` is never shared, so the row's own
            // data is the whole value and the expression stays the index's (#6229).
            Self::Magnitude => call(
                "node_magnitude",
                vec![
                    col(node, Node::ValueType),
                    col(node, Node::ValueNum),
                    col(node, Node::Data),
                ],
            ),
        }
    }

    /// The coercion of the comparison.
    const fn coercion(self) -> Coercion {
        match self {
            Self::EventTime | Self::Origin => Coercion::Temporal,
            Self::Magnitude => Coercion::Magnitude,
        }
    }
}

/// The range comparisons of one leaf: what they read and each operator with
/// its bound.
struct Range<'a> {
    leaf: &'a LeafPath,
    ranged: Ranged,
    bounds: Vec<(CompOp, Expr)>,
}

impl<'a> Builder<'a> {
    /// The anchors of the WHERE clause, in the order the statement takes
    /// them: the equalities, then the ranges [`Builder::range_entry`] admits,
    /// after the parts of a text (`super::grams`), then, when none gives one, the
    /// first `EXISTS` that has one.
    ///
    /// # Errors
    /// [`AqlError`] from the leaf steps' predicate lowering and from a bound
    /// the comparison itself refuses.
    pub(super) fn value_anchors(&mut self) -> Result<Vec<ValueAnchor>, AqlError> {
        let ir = self.ir;
        let Some(filter) = ir.filter.as_ref() else {
            return Ok(Vec::new());
        };
        let mut anchors = Vec::new();
        let mut ranges: Vec<Range<'_>> = Vec::new();
        let mut present = Vec::new();
        let mut parts = Vec::new();
        for conjunct in self.anchorable(filter) {
            match conjunct {
                Anchorable::Equality { leaf, texts } => {
                    anchors.extend(self.equality_anchor(leaf, &texts)?);
                }
                Anchorable::Exists { leaf } => present.push(leaf),
                Anchorable::Part { arms } => parts.push(arms),
                Anchorable::Range {
                    leaf,
                    ranged,
                    bounds,
                } => {
                    let bounds = bounds
                        .into_iter()
                        .map(|(op, bound)| Ok((op, self.operand_value(bound, ranged.coercion())?)))
                        .collect::<Result<Vec<_>, AqlError>>()?;
                    ranges.push(Range {
                        leaf,
                        ranged,
                        bounds,
                    });
                }
            }
        }
        // A leading anchor is the one entry of a streaming statement, which an
        // equality already gives.
        let leading = self.range_entry == RangeEntry::Leading;
        if leading && !anchors.is_empty() {
            return Ok(anchors);
        }
        for arms in parts {
            let anchor = self.part_anchor(&arms)?;
            let found = anchor.is_some();
            anchors.extend(anchor);
            if leading && found {
                return Ok(anchors);
            }
        }
        for range in ranges {
            let anchor = self.range_anchor(&range, leading)?;
            let found = anchor.is_some();
            anchors.extend(anchor);
            if leading && found {
                break;
            }
        }
        if anchors.is_empty() {
            for leaf in present {
                if let Some(anchor) = self.exists_anchor(leaf)? {
                    anchors.push(anchor);
                    break;
                }
            }
        }
        Ok(anchors)
    }

    /// The anchor of a top-level `EXISTS` of `leaf` in a statement that streams
    /// over the population: the first row of each version that holds a node row
    /// of the type, under the predicate, of the path's last node step, which
    /// `idx_node_hot_ehr_entry` gives by a skip scan of its leading `ehr_id`
    /// (PostgreSQL 18, "Multicolumn Indexes"). The path exists only in such a
    /// version, so the statement reads the rows of that type in place of every
    /// version of the store.
    ///
    /// # Errors
    /// [`AqlError`] from the type names and the step's predicate lowering.
    fn exists_anchor(&mut self, leaf: &LeafPath) -> Result<Option<ValueAnchor>, AqlError> {
        let Some((types, predicate)) = leaf_step(self.ir, leaf) else {
            return Ok(None);
        };
        let members = super::expr::type_literals(types)?;
        self.row_anchor(leaf, predicate, (true, true), |_, node| {
            Ok((
                col(node, Node::RmType).is_in(members.clone()),
                Expr::val(true),
            ))
        })
    }

    /// The string a bound value compares as, a string literal or a string
    /// parameter, or `None` for any other value: a `Raw` leaf compares with a
    /// number by its number (`Builder::value_test`), which no index holds.
    pub(super) fn anchor_text<'q>(&self, bind: &'q Bind) -> Option<&'q str>
    where
        'a: 'q,
    {
        match bind {
            Bind::Literal(TypedLit::String(text)) => Some(text),
            Bind::Param(name) => self.param_text(name),
            Bind::Literal(_) => None,
        }
    }

    /// The string the parameter `name` is bound to, or `None` for a
    /// parameter of any other type.
    pub(super) fn param_text(&self, name: &str) -> Option<&'a str> {
        match self.params.get(name) {
            Some(ParamValue::Str(text)) => Some(text),
            _ => None,
        }
    }

    /// The anchor of the equality of `leaf` with one of `texts`: the
    /// relationship target's ([`Self::target_anchor`]), or the value's.
    ///
    /// # Errors
    /// [`AqlError`] from the leaf step's predicate lowering.
    fn equality_anchor(
        &mut self,
        leaf: &LeafPath,
        texts: &[&str],
    ) -> Result<Option<ValueAnchor>, AqlError> {
        match self.target_anchor(leaf, texts) {
            Some(anchor) => Ok(Some(anchor)),
            None => self.value_anchor(leaf, texts),
        }
    }

    /// The anchor of the equality of `relationships/target/id/value` of a party
    /// root with one of `texts`: the parties whose latest version targets a party the
    /// texts name, from the open rows of `party_relationship_target`; `None` for
    /// any other leaf, a text that names no party, or a scope other than
    /// `LATEST_VERSION`.
    ///
    /// The table holds each target as
    /// [`crate::party_binding::derive::container`] reads it, so the anchor keeps
    /// every party the comparison keeps. Its open rows describe latest versions only,
    /// hence the scope.
    fn target_anchor(&mut self, leaf: &LeafPath, texts: &[&str]) -> Option<ValueAnchor> {
        if self.ir.domain != QueryDomain::Demographic || !leaf.anchor.is_empty() {
            return None;
        }
        let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
        if names != ["relationships", "target", "id", "value"] {
            return None;
        }
        let mut targets: Vec<uuid::Uuid> = texts
            .iter()
            .map(|text| crate::party_binding::derive::container(text))
            .collect::<Option<_>>()?;
        targets.sort_unstable();
        targets.dedup();
        let version = self.version_alias_of(leaf.source.0)?;
        if !self.reads_trunk_head(&version) {
            return None;
        }
        let key = self.node_key_of(&version);
        let alias = format!("ra{}", self.next_ctr());
        let (rows, head) = (format!("{alias}_t"), format!("{alias}_h"));
        // The head is read per row by its key, so the entry probes one head a party
        // and never scans the heads (PostgreSQL 18, "Scalar Subqueries").
        let mut content_key = Query::select();
        content_key
            .column((iden(head.as_str()), VoHead::TrunkHeadContentKey))
            .from_as(VoHead::Table, iden(head.as_str()))
            .and_where(col(&head, VoHead::VoId).eq(col(&rows, RelationshipTarget::SourceVoId)));
        let mut select = Query::select();
        select
            .distinct()
            .expr_as(col(&rows, RelationshipTarget::SourceVoId), Node::VoId)
            .expr_as(
                Expr::SubQuery(None, Box::new(content_key.into())),
                Node::SysVersion,
            )
            .from_as(RelationshipTarget::Table, iden(rows.as_str()))
            .and_where(match targets.as_slice() {
                [one] => col(&rows, RelationshipTarget::TargetPartyId).eq(Expr::val(*one)),
                _ => col(&rows, RelationshipTarget::TargetPartyId)
                    .is_in(targets.iter().map(|target| Expr::val(*target))),
            })
            .and_where(col(&rows, RelationshipTarget::ValidTo).is_null());
        Some(ValueAnchor {
            alias,
            version,
            key,
            tie: None,
            select,
        })
    }

    /// The anchor of the equality of `leaf` with one of `texts`, or `None`
    /// when no value index holds the leaf ([`text_leaf`]). On the `value`
    /// member a text in plain decimal form also reads the number of an
    /// ordinal or a scale ([`plain_decimal`]).
    ///
    /// # Errors
    /// [`AqlError`] from the leaf step's predicate lowering.
    fn value_anchor(
        &mut self,
        leaf: &LeafPath,
        texts: &[&str],
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some(kind) = text_leaf(&leaf.fragment) else {
            return Ok(None);
        };
        let Some((types, predicate)) = leaf_step(self.ir, leaf) else {
            return Ok(None);
        };
        if !types.contains("ELEMENT") {
            return Ok(None);
        }
        self.row_anchor(leaf, predicate, (false, true), |_, node| {
            Ok((
                col(node, Node::RmType).eq(Expr::cust(ELEMENT_LITERAL)),
                text_test(node, kind, texts),
            ))
        })
    }

    /// The anchor of the range comparisons of one leaf, or `None` when the
    /// leaf's step can bind a row that does not carry the value.
    ///
    /// # Errors
    /// [`AqlError`] from the leaf step's predicate lowering.
    fn range_anchor(
        &mut self,
        range: &Range<'_>,
        first: bool,
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some((types, predicate)) = leaf_step(self.ir, range.leaf) else {
            return Ok(None);
        };
        if !range.ranged.binds(types) {
            return Ok(None);
        }
        let ranged = range.ranged;
        let first = first || !self.streaming;
        self.row_anchor(range.leaf, predicate, (first, true), |_, node| {
            let tests = range
                .bounds
                .iter()
                .map(|(op, bound)| ranged.read(node).binary(binoper(*op), bound.clone()))
                .reduce(ExprTrait::and)
                .unwrap_or_else(|| Expr::val(true));
            Ok((
                Expr::cust_with_exprs(
                    format!("$1 IN ({})", ranged.literals()),
                    [col(node, Node::RmType)],
                ),
                tests,
            ))
        })
    }

    /// The versions some node row of which satisfies, under `predicate`, the
    /// two conditions `of` states of a row, its RM type and the test of its
    /// value, as an anchor of `leaf`'s versioned object; `None` when the
    /// leaf's source has no version row.
    ///
    /// `first` keeps the first such row of each version and no `DISTINCT`;
    /// `alone` says that `leaf` is the one leaf the conditions read, so the item
    /// may be tied to the row the SELECT binds it to.
    ///
    /// # Errors
    /// [`AqlError`] from the predicate lowering.
    pub(super) fn row_anchor(
        &mut self,
        leaf: &LeafPath,
        predicate: Option<&ir::NodeConstraint>,
        (first, alone): (bool, bool),
        of: impl Fn(&Self, &str) -> Result<(Expr, Expr), AqlError>,
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some(version) = self.version_alias_of(leaf.source.0) else {
            return Ok(None);
        };
        let key = self.node_key_of(&version);
        let alias = format!("va{}", self.next_ctr());
        let node = format!("{alias}_n");
        let mut select = self.anchor_rows(&node, predicate, &of, false)?;
        select
            .column((iden(node.as_str()), Node::VoId))
            .column((iden(node.as_str()), Node::SysVersion));
        let flat = first && !self.streaming;
        // A leaf the SELECT already binds is read off that one row, so the
        // flat item is tied to it: one item row a statement row, no probe.
        let bound = if flat && alone {
            let (start, rest) = self.walk_start(leaf)?;
            rest.is_empty().then_some(start)
        } else {
            None
        };
        let mut tie = None;
        if let Some(start) = &bound {
            select.column((iden(node.as_str()), Node::Num));
            tie = Some(
                [Node::VoId, Node::SysVersion, Node::Num]
                    .into_iter()
                    .map(|column| col(&alias, column).eq(col(start, column)))
                    .reduce(ExprTrait::and)
                    .unwrap_or_else(|| Expr::val(true)),
            );
        } else if first {
            // In the flat shape the probe joins the statement beside the
            // item, correlated to the leaf's source row too, so it runs only
            // for the rows the containment keeps.
            let row = if flat { alias.as_str() } else { node.as_str() };
            let earlier = format!("{alias}_e");
            let mut before = self.anchor_rows(&earlier, predicate, &of, true)?;
            before
                .expr(Expr::val(1))
                .and_where(col(&earlier, Node::VoId).eq(col(row, Node::VoId)))
                .and_where(col(&earlier, Node::SysVersion).eq(col(row, Node::SysVersion)))
                .and_where(col(&earlier, Node::Num).lt(col(row, Node::Num)))
                // The fence keeps the probe correlated: without it the planner
                // makes it an anti-join over every row the range keeps.
                .offset(0);
            if flat {
                if let Some(source) = self.node_alias.get(&leaf.source.0) {
                    before.and_where(col(source, Node::VoId).eq(col(row, Node::VoId)));
                }
                select.column((iden(node.as_str()), Node::Num));
                let mut once = Expr::exists(before).not();
                // The item carries its latest version, read by the head's
                // key, so the version row is probed by its whole key and never
                // by its object alone, every version a shared tree spans (#4944).
                if self.reads_trunk_head(&version) {
                    let head = format!("{alias}_h");
                    select
                        .join_as(
                            JoinType::InnerJoin,
                            VoHead::Table,
                            iden(head.as_str()),
                            col(&head, VoHead::VoId).eq(col(&node, Node::VoId)).and(
                                col(&head, VoHead::TrunkHeadContentKey)
                                    .eq(col(&node, Node::SysVersion)),
                            ),
                        )
                        .expr_as(col(&head, VoHead::TrunkHeadSysVersion), iden(HEAD_VERSION));
                    once = once.and(
                        derived_col(&alias, HEAD_VERSION).eq(col(&version, VersionRow::SysVersion)),
                    );
                }
                tie = Some(once);
            } else {
                select.and_where(Expr::exists(before).not());
            }
        } else {
            select.distinct();
        }
        Ok(Some(ValueAnchor {
            alias,
            version,
            key,
            tie,
            select,
        }))
    }

    /// The hot node rows `node` that satisfy `of` under `predicate`, with no
    /// column selected yet.
    ///
    /// `probe` states each condition but the tier as `(…) IS TRUE`, which no
    /// index matches, so the earlier-row probe reads a version's rows by
    /// `node_hot_pkey` whatever the statistics say (#6243).
    fn anchor_rows(
        &self,
        node: &str,
        predicate: Option<&ir::NodeConstraint>,
        of: &impl Fn(&Self, &str) -> Result<(Expr, Expr), AqlError>,
        probe: bool,
    ) -> Result<SelectStatement, AqlError> {
        let fence = |cond: Expr| {
            if probe {
                Expr::cust_with_exprs("($1) IS TRUE", [cond])
            } else {
                cond
            }
        };
        let mut select = Query::select();
        select.from_as(Node::Table, iden(node));
        select.and_where(hot(node, Node::Tier));
        let (of_type, test) = of(self, node)?;
        select.and_where(fence(of_type));
        if let Some(predicate) = predicate {
            for cond in self.node_constraint_conds(node, predicate)? {
                select.and_where(fence(cond));
            }
        }
        select.and_where(fence(test));
        Ok(select)
    }
}

/// The RM types and the predicate of the node step `leaf`'s fragment is read
/// from: its last structure step, or its source.
pub(super) fn leaf_step<'a>(
    ir: &'a ir::QueryIr,
    leaf: &'a LeafPath,
) -> Option<(&'a ir::TypeSet, Option<&'a ir::NodeConstraint>)> {
    match leaf.anchor.last() {
        Some(step) => Some((&step.node_types, step.predicate.as_ref())),
        None => match ir.sources.get(leaf.source.0) {
            Some(ir::Source::Rm(source)) => Some((&source.rm_type, None)),
            _ => None,
        },
    }
}

/// What a comparison of `leaf` under `op` and `coercion` reads of a node row
/// an index holds, or `None` for any other comparison.
pub(super) fn ranged(leaf: &LeafPath, op: CompOp, coercion: Coercion) -> Option<Ranged> {
    if op == CompOp::Ne || leaf.fragment.iter().any(|step| step.predicate.is_some()) {
        return None;
    }
    let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
    match (coercion, names.as_slice()) {
        (Coercion::Temporal, ["time", "value"]) => Some(Ranged::EventTime),
        (Coercion::Temporal, ["origin", "value"]) => Some(Ranged::Origin),
        (Coercion::Magnitude, ["value", "magnitude"]) if op != CompOp::Eq => {
            Some(Ranged::Magnitude)
        }
        _ => None,
    }
}

/// The column of a flat anchor on a leaf only the WHERE reads, under
/// `LATEST_VERSION`, that holds its row's latest version.
const HEAD_VERSION: &str = "head_version";

/// One anchor ([`Builder::value_anchors`]): the versions some node row of
/// which carries a value, as a FROM item linked to the version row of the
/// leaf's versioned object.
pub(super) struct ValueAnchor {
    /// The item's alias.
    pub(super) alias: String,
    /// The `version` alias the item links to.
    pub(super) version: String,
    /// The column the item's `sys_version` joins: the node key of the version
    /// row under its scope (`head::node_key`, #4944).
    key: Expr,
    /// What makes a flat item one row a statement row: its row is the row
    /// the SELECT binds the leaf to, or no earlier row of its version is one
    /// the item would also keep, the first row of each version.
    tie: Option<Expr>,
    /// The item: `SELECT DISTINCT vo_id, sys_version FROM node …`, or the
    /// first row of each version for a range.
    pub(super) select: SelectStatement,
}

impl ValueAnchor {
    /// The item `select` as `alias`, linked to the version row `version` by
    /// the node key `key`.
    pub(super) const fn new(
        alias: String,
        version: String,
        key: Expr,
        select: SelectStatement,
    ) -> Self {
        Self {
            alias,
            version,
            key,
            tie: None,
            select,
        }
    }

    /// The join condition between the item and its version row.
    pub(super) fn link(&self) -> Expr {
        let link = col(&self.alias, Node::VoId)
            .eq(col(&self.version, VersionRow::VoId))
            .and(col(&self.alias, Node::SysVersion).eq(self.key.clone()));
        match &self.tie {
            Some(tie) => link.and(tie.clone()),
            None => link,
        }
    }
}

/// Which value index an equality of a fragment path compares against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextLeaf {
    /// The code `ext.node_code` yields: the `defining_code` of a coded text,
    /// or of the symbol of an ordinal or a scale.
    Code,
    /// The search text `ext.node_search_text` yields: a `DV_IDENTIFIER` id,
    /// a `DV_QUANTITY`'s units or a symbol's value.
    Search,
    /// The `value` member, which is the search text of every value but a
    /// `DV_ORDINAL` or a `DV_SCALE`, whose `value` is the number
    /// `ext.node_number` yields.
    Value,
}

/// The value index an equality of the fragment path `steps` compares
/// against, for every `ELEMENT` row that can satisfy it; `None` for a path
/// no value index holds.
pub(super) fn text_leaf(steps: &[FragmentStep]) -> Option<TextLeaf> {
    if steps.iter().any(|step| step.predicate.is_some()) {
        return None;
    }
    let names: Vec<&str> = steps.iter().map(|step| step.name.as_str()).collect();
    match names.as_slice() {
        ["value", "defining_code", "code_string"]
        | ["value", "symbol", "defining_code", "code_string"] => Some(TextLeaf::Code),
        ["value", "id" | "units"] | ["value", "symbol", "value"] => Some(TextLeaf::Search),
        ["value", "value"] => Some(TextLeaf::Value),
        _ => None,
    }
}

/// The test that the text an index holds of the `ELEMENT` row `node` under
/// `kind` is one of `texts`. On the `value` member a text in plain decimal form
/// also reads the number of an ordinal or a scale ([`plain_decimal`]), and a
/// date also the stored ones it equals (`super::instants`).
pub(super) fn text_test(node: &str, kind: TextLeaf, texts: &[&str]) -> Expr {
    let (function, column) = match kind {
        TextLeaf::Code => ("node_code", Node::ValueCode),
        TextLeaf::Search | TextLeaf::Value => ("node_search_text", Node::ValueText),
    };
    // NOTE: our own design (#6090), a DV_ORDINAL's or DV_SCALE's `value` is a number
    // that equals a text only when the text is its plain decimal rendering.
    let numbers: Vec<&str> = if kind == TextLeaf::Value {
        texts
            .iter()
            .copied()
            .filter(|text| plain_decimal(text))
            .collect()
    } else {
        Vec::new()
    };
    let search = held_value(node, function, column);
    let mut test = match texts {
        [text] => search.clone().eq(Expr::val(*text)),
        _ => in_hidden_set(search.clone(), texts.iter().copied(), SetElement::Text),
    };
    if kind == TextLeaf::Value
        && let Some(dated) = super::instants::at_the_instants(&search, texts)
    {
        test = test.or(dated);
    }
    if numbers.is_empty() {
        return test;
    }
    let number = held_value(node, "node_number", Node::ValueNum);
    test.or(match numbers.as_slice() {
        [one] => number.eq(Expr::cust_with_exprs(
            "CAST($1 AS numeric)",
            [Expr::val(*one)],
        )),
        _ => in_hidden_set(number, numbers.iter().copied(), SetElement::Numeric),
    })
}

/// What `function` reads of the value of the `ELEMENT` row `node`, from its
/// typed `column` or its fragment: the expression a value index holds.
pub(super) fn held_value(node: &str, function: &str, column: Node) -> Expr {
    // NOTE: crate::storage::shared::UNSHARED, `value` is never shared, so the row's own
    // data is the whole value and the expression stays the index's (#6229).
    call(
        function,
        vec![
            col(node, Node::ValueType),
            col(node, column),
            col(node, Node::Data),
        ],
    )
}

/// Whether `value` equals one of `members`, bound as one array of
/// `element`s and read through an initplan, so a custom plan sees the set no
/// better than the generic plan does and the statement settles on the
/// generic one (`PostgreSQL` docs, `PREPARE`, "Notes"; #6544).
pub(super) fn in_hidden_set<'a>(
    value: Expr,
    members: impl Iterator<Item = &'a str>,
    element: SetElement,
) -> Expr {
    let template = match element {
        SetElement::Text => "$1 = ANY(CAST((SELECT CAST($2 AS text[])) AS text[]))".to_owned(),
        SetElement::Numeric => {
            "$1 = ANY(CAST((SELECT CAST($2 AS numeric[])) AS numeric[]))".to_owned()
        }
        SetElement::Moment(kinds) => format!(
            "$1 = ANY(CAST((SELECT array_agg({}) FROM unnest(CAST($2 AS text[])) AS listed(v)) \
             AS timestamptz[]))",
            reading(kinds, "listed.v")
        ),
    };
    let members = Value::Array(
        ArrayType::String,
        Some(Box::new(members.map(Value::from).collect())),
    );
    Expr::cust_with_exprs(template, [value, Expr::val(members)])
}

/// The element type the members of a hidden set are bound as.
#[derive(Debug, Clone, Copy)]
pub(super) enum SetElement {
    Text,
    Numeric,
    /// The date/time of these kinds that a text names, each text read once.
    Moment(TemporalKinds),
}

/// Whether `text` is how a number renders as text, `-?digits[.digits]`: a
/// `numeric` and a JSON number both render in plain notation (PostgreSQL 18,
/// "Numeric Types"), so a text of any other form equals no number.
fn plain_decimal(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(whole, fraction)| {
            (whole, Some(fraction))
        });
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && fraction.is_none_or(digits)
}
