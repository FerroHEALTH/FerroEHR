// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Value-expression lowering: the design's **path split** for a data leaf, the
//! typed coercions (QUERY master03 §Comparison operators + §ORDER BY), VERSION /
//! EHR metadata fields, ORDER BY, and paging.
//!
//! No openEHR spec governs the extraction mechanics — this is our own design.
//! A leaf reads its `data` fragment inline off the deepest node bound for its
//! anchor: the source node for an empty anchor, else the node a SELECT or
//! WHERE binding holds for that step prefix (`Builder::bind_select_paths`, the
//! `condition` module). Steps left below the deepest bound node (an ORDER BY
//! key) are walked by a **correlated subquery** (one attribute step per hop,
//! promoted-column filters per step) that takes the first match in document
//! order; a function argument in SELECT is bound like a column
//! (`Builder::bind_select_paths`), and an aggregate walks every item
//! (`Builder::leaf_items`). The extracted fragment is coerced per the resolved [`Coercion`]; a
//! missing path reads `NULL`, so a test of it is unknown under SQL's
//! three-valued logic, and a read never multiplies rows.

use sea_query::{Expr, ExprTrait as _, Order, Query, WindowStatement};

use crate::aql::error::{AnalysisError, AqlError, SqlError};
use crate::aql::ir::{
    Coercion, EhrField, LeafPath, OrderKey, PathTarget, QueryIr, SUBJECT_IS_SELF, Source,
    StructureStep, VersionField,
};
use crate::db::iden::{Ehr, Node, VersionRow};
use crate::storage::promoted::{PROMOTED_LEAVES, PromotedKind};

use super::coerce::{coerce_value, raw_order_modes, target_types};
use super::compact::{compact_read, subject_is_self};
use super::expr::{
    call, cast, col, derived_col, extract_base, fragment_source, iden, order_coercion, to_jsonb,
    version_field_expr,
};
use super::folder_refs::FolderRefs;
use super::from::{attribute_child, is_vo_root_type};
use super::jsonpath::jsonpath_vars;
use super::{Builder, ValueMode};
use crate::aql::fragment::{Condition, FragmentPath, PathStep};
use openehr_query::lexer::CompOp;

impl Builder<'_> {
    // ── value expressions (the path split) ──────────────────────────────────

    /// Lower an identified path to a value expression, discriminated by what it
    /// addresses (QUERY master03 §Identified Paths / §Identified expression).
    pub(super) fn value_expr(
        &mut self,
        target: &PathTarget,
        mode: ValueMode,
    ) -> Result<Expr, AqlError> {
        match target {
            PathTarget::Data(leaf) => self.data_leaf_expr(leaf, mode),
            PathTarget::Version { source, field } => {
                let voa = self.version_vo.get(&source.0).cloned().ok_or_else(|| {
                    SqlError::Unsupported("VERSION path without a bound version".to_owned())
                })?;
                Ok(version_field_expr(&voa, || self.ensure_audit(&voa), *field))
            }
            PathTarget::Attestations { leaf, last } => self.attestation_value(leaf, *last, mode),
            PathTarget::Ehr { source, field } => {
                let alias = self.ehr_alias.get(&source.0).cloned().ok_or_else(|| {
                    SqlError::Unsupported("EHR path without a bound EHR".to_owned())
                })?;
                Ok(ehr_field_expr(&alias, *field, &self.ctx.system_id))
            }
            // A scalar leaf under `e/ehr_status` (e.g. `.../subject/...`,
            // `.../is_queryable`): join the EHR_STATUS root, then extract from
            // its node subtree via the same path split as any data leaf. RM 1.2.0
            // `EHR.ehr_status` (`docs/specs/openehr/RM/docs/ehr/`).
            PathTarget::EhrStatus(leaf) => {
                if let Some(expr) = self.subject_column_expr(leaf, mode) {
                    return Ok(expr);
                }
                self.ensure_ehr_status_root(leaf.source.0)?;
                self.data_leaf_expr(leaf, mode)
            }
        }
    }

    /// Lowers a data leaf to a value expression through the design's path
    /// split.
    ///
    /// # Errors
    /// [`AqlError`] from resolving the source node, a predicate or the
    /// fragment path.
    pub(super) fn data_leaf_expr(
        &mut self,
        leaf: &LeafPath,
        mode: ValueMode,
    ) -> Result<Expr, AqlError> {
        // The server-assigned OBJECT_VERSION_ID (`uid[/value]`) is synthesized
        // from the joined `version`, not stored in the fragment (uid synthesis).
        if let Some(expr) = self.version_uid_expr(leaf, mode) {
            return Ok(expr);
        }
        // A registered promoted leaf reads its indexed `node` column instead of
        // the correlated subtree extraction (fast path).
        if let Some(expr) = self.promoted_leaf_expr(leaf, mode) {
            return Ok(expr);
        }
        // A COMPOSITION's template id is the indexed `version.template_id`.
        if let Some(expr) = self.version_template_expr(leaf, mode) {
            return Ok(expr);
        }
        let src = self.source_node(leaf.source.0)?;
        let root_conds = leaf
            .root_predicate
            .as_ref()
            .map(|p| self.node_constraint_conds(&src, p))
            .transpose()?;
        let fragment = self.fragment_path(leaf)?;
        let jp = fragment.as_ref().map(|(jp, _)| jp.clone());
        // NOTE: QUERY master03 §Identified Paths is silent on projecting a
        // list-valued fragment path — our own decision: every match as ONE
        // jsonb array cell; scalar contexts keep the first-match extraction.
        let projected_array =
            matches!(mode, ValueMode::Projection) && jp.is_some() && leaf.fragment_multi_valued();
        let presence = self.presence_only;
        let refs = self.folder_refs();
        let refs = refs.as_ref();
        let extract = |alias: &str, root: Option<&str>| -> Expr {
            let vars = fragment.as_ref().and_then(|(_, v)| v.clone());
            match (&jp, projected_array) {
                (Some(jp), true) => super::expr::jsonb_path_array(
                    fragment_source(alias, Some(jp), root, refs),
                    jp,
                    vars,
                ),
                _ => fragment_read(alias, leaf, jp.as_deref(), vars, presence, (root, refs)),
            }
        };

        let (start, rest) = self.walk_start(leaf)?;
        if rest.is_empty() {
            let value = if let Some(read) = self.event_time_of(leaf, mode) {
                col(&start, read)
            } else {
                let base = extract(&start, self.root_version_alias(&start).as_deref());
                coerce_value(base, mode, leaf.types.names())
            };
            // A root predicate guards the inline read: the value only exists
            // where the source node satisfies it (QUERY master03 §Identified
            // Paths — a node predicate qualifies the object the path reads).
            return Ok(match all_of(root_conds) {
                Some(cond) => sea_query::CaseStatement::new().case(cond, value).into(),
                None => value,
            });
        }

        let (mut sub, aliases) = self.anchored_walk(&start, rest)?;
        let last = aliases.last().cloned().ok_or_else(|| {
            SqlError::Unsupported("an anchored read with no walked step".to_owned())
        })?;
        if let Some(conds) = root_conds {
            for cond in conds {
                sub.and_where(cond);
            }
        }
        let base = extract(&last, None);
        sub.expr(coerce_value(base, mode, leaf.types.names()));
        // NOTE: QUERY master03 §ORDER BY is silent on a key reaching several nodes;
        // an unbound step reads the first match in document order.
        sub.order_by_expr(col(&last, Node::Num), Order::Asc);
        sub.limit(1);
        Ok(Expr::from(sub))
    }

    /// The `node.event_time` column a temporal value of `leaf` reads, when
    /// the leaf is the `time/value` of an event row or the `origin/value` of
    /// a history row and the walk binds its node row: the writer fills the
    /// column with `ext.openehr_timestamp` of that same text, so the column
    /// is the coerced value itself and no JSON is read for it (#7553).
    pub(super) fn event_time_of(&self, leaf: &LeafPath, mode: ValueMode) -> Option<Node> {
        let ValueMode::Value(Coercion::Temporal) = mode else {
            return None;
        };
        let read = super::anchor::ranged(leaf, CompOp::Eq, Coercion::Temporal)?;
        let (types, _) = super::anchor::leaf_step(self.ir, leaf)?;
        (matches!(
            read,
            super::anchor::Ranged::EventTime | super::anchor::Ranged::Origin
        ) && read.binds(types))
        .then_some(Node::EventTime)
    }

    /// Builds the correlated walk over `steps` from the node `start`, shared by
    /// the scalar extraction ([`Self::data_leaf_expr`]) and the per-row item
    /// walk ([`Self::leaf_items`]).
    ///
    /// The walk joins one `node` alias per step, each reached as the
    /// step's attribute child of the previous node
    /// ([`super::from::attribute_child`]) and filtered by the step's types and
    /// predicate. Returns the statement (FROM/WHERE only) and the alias of
    /// each step's node, in step order.
    ///
    /// # Errors
    /// [`AqlError`] from a step predicate's lowering.
    pub(super) fn anchored_walk(
        &mut self,
        start: &str,
        steps: &[StructureStep],
    ) -> Result<(sea_query::SelectStatement, Vec<String>), AqlError> {
        let mut sub = Query::select();
        let mut aliases: Vec<String> = Vec::with_capacity(steps.len());
        for step in steps {
            let alias = format!("s{}", self.next_ctr());
            let parent = aliases.last().map_or(start, String::as_str);
            let conds = self.step_conds(&alias, parent, step)?;
            sub.from_as(Node::Table, iden(alias.as_str()));
            for cond in conds {
                sub.and_where(cond);
            }
            aliases.push(alias);
        }
        Ok((sub, aliases))
    }

    /// The conditions that make the node `alias` the one `step` reaches from
    /// `parent`: the hot tier, the attribute child ([`attribute_child`]), the
    /// step's RM types and its predicate.
    ///
    /// # Errors
    /// [`AqlError`] from the step predicate's lowering.
    pub(super) fn step_conds(
        &self,
        alias: &str,
        parent: &str,
        step: &StructureStep,
    ) -> Result<Vec<Expr>, AqlError> {
        let mut conds = vec![
            super::expr::hot(alias, Node::Tier),
            attribute_child(alias, parent, &step.attribute),
        ];
        conds.extend(super::expr::type_cond(alias, &step.node_types)?);
        if let Some(pred) = &step.predicate {
            conds.extend(self.node_constraint_conds(alias, pred)?);
        }
        Ok(conds)
    }

    /// Builds the correlated walk over every data item a path selects in the
    /// current row, or `None` when the path selects at most one.
    ///
    /// Returns the walk ([`ItemWalk`]): the subquery (FROM/WHERE only), the
    /// coerced per-item value, and the node each walked step binds.
    /// The walk starts at the deepest node the SELECT bindings hold for the
    /// leaf's anchor ([`Self::walk_start`]), descends the unbound anchor steps,
    /// and, for a list-valued fragment tail (`links`, `participations`,
    /// `identifiers`, `mappings`), adds the set-returning `jsonb_path_query`
    /// so every element is an item. The source's root predicate is part of the
    /// walk. `None` for a single-valued read off a bound or source node, uid
    /// synthesis, a promoted column, and a VERSION or EHR field, where the
    /// scalar [`Self::value_expr`] already reads the one item exactly.
    ///
    /// # Errors
    /// [`AqlError`] from resolving the source node, a predicate or the
    /// fragment path.
    pub(super) fn leaf_items(
        &mut self,
        target: &PathTarget,
        mode: ValueMode,
    ) -> Result<Option<ItemWalk>, AqlError> {
        let leaf = match target {
            PathTarget::Data(leaf) => leaf,
            PathTarget::EhrStatus(leaf) => {
                if self.subject_column_expr(leaf, mode).is_some() {
                    return Ok(None);
                }
                self.ensure_ehr_status_root(leaf.source.0)?;
                leaf
            }
            PathTarget::Attestations { leaf, last: false } => {
                return Ok(Some(self.attestation_walk(leaf, mode)?.0));
            }
            PathTarget::Version { .. }
            | PathTarget::Ehr { .. }
            | PathTarget::Attestations { last: true, .. } => return Ok(None),
        };
        if self.has_column_read(leaf, mode) {
            return Ok(None);
        }
        let fragment = self.fragment_path(leaf)?;
        let multi = fragment.is_some() && leaf.fragment_multi_valued();
        let (start, rest) = self.walk_start(leaf)?;
        if rest.is_empty() && !multi {
            return Ok(None);
        }
        let src = self.source_node(leaf.source.0)?;
        let (mut sub, aliases) = self.anchored_walk(&start, rest)?;
        let last = aliases.last().cloned().unwrap_or_else(|| start.clone());
        let root = self.root_version_alias(&last);
        let refs = self.folder_refs();
        let refs = refs.as_ref();
        let base = match (fragment, multi) {
            (Some((jp, vars)), true) => fragment_items(
                &mut sub,
                fragment_source(&last, Some(&jp), root.as_deref(), refs),
                &jp,
                vars,
                self.next_ctr(),
            ),
            (fragment, _) => {
                let (jp, vars) = fragment.unzip();
                fragment_read(
                    &last,
                    leaf,
                    jp.as_deref(),
                    vars.flatten(),
                    self.presence_only,
                    (root.as_deref(), refs),
                )
            }
        };
        if let Some(pred) = &leaf.root_predicate {
            for c in self.node_constraint_conds(&src, pred)? {
                sub.and_where(c);
            }
        }
        let bound_steps = leaf.anchor.len().saturating_sub(rest.len());
        let mut prefix: Vec<StructureStep> =
            leaf.anchor.iter().take(bound_steps).cloned().collect();
        let mut bindings = Vec::with_capacity(rest.len());
        for (step, alias) in rest.iter().zip(aliases) {
            prefix.push(step.clone());
            bindings.push(super::StepBinding {
                source: leaf.source.0,
                steps: prefix.clone(),
                alias,
            });
        }
        Ok(Some(ItemWalk {
            sub,
            item: coerce_value(base, mode, leaf.types.names()),
            bindings,
        }))
    }

    /// Reads `leaf`'s value off the node `at` its anchor reaches.
    ///
    /// Returns the coerced value, plus, for a list-valued fragment tail, the
    /// subquery whose FROM yields one element per row (the value then names
    /// the element), and `None` for a single-valued read.
    ///
    /// # Errors
    /// [`AqlError`] from the fragment path's lowering.
    pub(super) fn item_at(
        &mut self,
        leaf: &LeafPath,
        mode: ValueMode,
        at: &str,
    ) -> Result<(Option<sea_query::SelectStatement>, Expr), AqlError> {
        let fragment = self.fragment_path(leaf)?;
        let multi = fragment.is_some() && leaf.fragment_multi_valued();
        let root = self.root_version_alias(at);
        let refs = self.folder_refs();
        let refs = refs.as_ref();
        Ok(match (fragment, multi) {
            (Some((jp, vars)), true) => {
                let mut sub = Query::select();
                let base = fragment_items(
                    &mut sub,
                    fragment_source(at, Some(&jp), root.as_deref(), refs),
                    &jp,
                    vars,
                    self.next_ctr(),
                );
                (Some(sub), coerce_value(base, mode, leaf.types.names()))
            }
            (fragment, _) => {
                let (jp, vars) = fragment.unzip();
                let base = fragment_read(
                    at,
                    leaf,
                    jp.as_deref(),
                    vars.flatten(),
                    self.presence_only,
                    (root.as_deref(), refs),
                );
                (None, coerce_value(base, mode, leaf.types.names()))
            }
        })
    }

    /// Whether `leaf` reads a column rather than its fragment: uid synthesis,
    /// a promoted column or the version's template id, each one exact value.
    pub(super) fn has_column_read(&mut self, leaf: &LeafPath, mode: ValueMode) -> bool {
        self.version_uid_expr(leaf, mode).is_some()
            || self.promoted_leaf_expr(leaf, mode).is_some()
            || self.version_template_expr(leaf, mode).is_some()
            || self.subject_column_expr(leaf, mode).is_some()
    }

    /// Hosts a correlated `EXISTS` of the WHERE clause so the planner keeps it
    /// correlated, and returns the boolean to test.
    ///
    /// On the flat shape the sublink is returned as is. On the streaming shape
    /// a bare WHERE sublink may be pulled up and decorrelated into a
    /// corpus-wide Materialize, so it is hosted in a `LATERAL` behind the
    /// `OFFSET 0` fence (a `LIMIT 1` inside the sublink is no fence), which
    /// pins the per-row `SubPlan`: one boolean per outer row either way. No
    /// openEHR spec governs the plan shape — our own design.
    pub(super) fn correlated_exists(&mut self, sub: sea_query::SelectStatement) -> Expr {
        if !self.streaming {
            return Expr::exists(sub);
        }
        let probe = format!("p{}", self.next_ctr());
        let mut wrapper = Query::select();
        wrapper.expr_as(Expr::exists(sub), iden("hit"));
        wrapper.offset(0);
        self.q.join_lateral(
            sea_query::JoinType::Join,
            wrapper,
            iden(probe.as_str()),
            Expr::val(true),
        );
        derived_col(&probe, "hit")
    }

    /// The server-assigned `OBJECT_VERSION_ID` for a `uid` / `uid/value` path on
    /// a versioned-object-root variable (uid synthesis). The uid is assigned at commit and
    /// is **not** persisted in the canonical fragment (the REST read path injects
    /// it — `service::ehr::meta::with_uid`), so an AQL jsonb extraction finds
    /// nothing; QUERY master03 §Identified paths lists `COMPOSITION.uid.value` as
    /// normative, so it is synthesized here from the already-joined `version`
    /// via the same law as the wire id (RM common master06 §Version
    /// Identification): `vo_id::creating_system_id::version_tree_id`. `None`
    /// (fall through to the stored fragment) for a contained object's own `uid`,
    /// any predicate on the path, or a source with no versioned-object root.
    pub(super) fn version_uid_expr(&mut self, leaf: &LeafPath, mode: ValueMode) -> Option<Expr> {
        let (uid, whole) = self.version_uid_text(leaf)?;
        if !whole {
            // `uid/value` → the OBJECT_VERSION_ID string (compared/ordered as text).
            return Some(uid);
        }
        // `uid` → the whole OBJECT_VERSION_ID object, only as a projected
        // cell; a non-projection use falls through (not a normative shape).
        matches!(mode, ValueMode::Projection).then(|| {
            call(
                "jsonb_build_object",
                vec![
                    Expr::val("_type"),
                    Expr::val("OBJECT_VERSION_ID"),
                    Expr::val("value"),
                    uid,
                ],
            )
        })
    }

    /// The synthesized uid text of a direct `uid[/value]` path on a
    /// versioned-object root ([`Self::version_uid_expr`]), with whether the
    /// path names the whole `uid` object.
    pub(super) fn version_uid_text(&mut self, leaf: &LeafPath) -> Option<(Expr, bool)> {
        // Only a direct `uid[/value]` — no structure hop, no path predicate.
        if !leaf.anchor.is_empty()
            || leaf.root_predicate.is_some()
            || leaf.fragment.iter().any(|s| s.predicate.is_some())
        {
            return None;
        }
        let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
        let whole = match names.as_slice() {
            ["uid", "value"] => false,
            ["uid"] => true,
            _ => return None,
        };
        // The source must be a versioned-object root: only there does the server
        // assign the OBJECT_VERSION_ID (a contained OBSERVATION's `uid` is its
        // own stored value, if any).
        let Some(Source::Rm(r)) = self.ir.sources.get(leaf.source.0) else {
            return None;
        };
        if r.rm_type.is_empty() || !r.rm_type.names().iter().all(|t| is_vo_root_type(t)) {
            return None;
        }
        let voa = self.vo_alias.get(&leaf.source.0).cloned()?;
        let uid = version_field_expr(&voa, || self.ensure_audit(&voa), VersionField::Uid);
        Some((uid, whole))
    }

    /// The committed template id of a `COMPOSITION` root, compared as text:
    /// `version.template_id`, which the commit path fills from the same
    /// `archetype_details/template_id/value` (RM common `ARCHETYPED.template_id`)
    /// and `idx_version_hot_template` indexes, instead of extracting the leaf
    /// from every root's fragment (#4090). `None` for any other leaf, source
    /// or mode. No openEHR spec governs the lowering: our own design.
    fn version_template_expr(&self, leaf: &LeafPath, mode: ValueMode) -> Option<Expr> {
        if !matches!(mode, ValueMode::Value(Coercion::Text))
            || !version_template_leaf(self.ir, leaf)
        {
            return None;
        }
        let voa = self.vo_alias.get(&leaf.source.0)?;
        Some(col(voa, VersionRow::TemplateId))
    }

    /// The subject of the current `EHR_STATUS`, compared as text:
    /// `ehr.subject_id` and `ehr.subject_namespace`, the copy of
    /// `subject/external_ref` the commit path keeps on the EHR row under
    /// `uq_ehr_subject` (clinical migration 0002), instead of joining every
    /// `EHR_STATUS` root and reading the leaf out of its fragment (#4442).
    /// `None` for any other leaf, source or mode. No openEHR spec governs the
    /// lowering: our own design.
    fn subject_column_expr(&self, leaf: &LeafPath, mode: ValueMode) -> Option<Expr> {
        // `id/value` is a String on every OBJECT_ID, so the mixed-type (`Raw`)
        // read of the abstract `id` compares it as text, as `Text` does.
        if !matches!(
            mode,
            ValueMode::Value(Coercion::Text | Coercion::Raw) | ValueMode::RawText
        ) || !leaf.anchor.is_empty()
            || leaf.root_predicate.is_some()
            || leaf.fragment.iter().any(|s| s.predicate.is_some())
        {
            return None;
        }
        let Some(Source::Ehr(_)) = self.ir.sources.get(leaf.source.0) else {
            return None;
        };
        let ehr = self.ehr_alias.get(&leaf.source.0)?;
        let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
        match names.as_slice() {
            ["subject", "external_ref", "id", "value"] => Some(col(ehr, Ehr::SubjectId)),
            ["subject", "external_ref", "namespace"] => Some(col(ehr, Ehr::SubjectNamespace)),
            _ => None,
        }
    }

    /// The promoted-leaf fast path:
    /// when `leaf` addresses a registered promoted leaf on its versioned-object
    /// root and the requested `mode` matches the column's kind, read
    /// `node.<column>` (indexed) instead of lowering the correlated subtree
    /// extraction + coercion. `None` (fall through to the general lowering) for
    /// every non-promoted leaf, a projection / raw-numeric read, any predicate
    /// along the path (a column cannot honor one), or a coercion mismatch. No
    /// openEHR spec governs the lowering — our own design
    /// (`crate::storage::promoted`).
    pub(super) fn promoted_leaf_expr(&self, leaf: &LeafPath, mode: ValueMode) -> Option<Expr> {
        let column = promoted_column(self.ir, leaf, mode)?;
        let alias = self.node_alias.get(&leaf.source.0)?;
        Some(col(alias, column))
    }

    /// The leaf's fragment jsonpath plus the bound filter variables of any
    /// predicated fragment step, or `None` when the leaf addresses the whole
    /// anchor node ([`Self::fragment_program`] written as SQL/JSON path text).
    pub(super) fn fragment_path(
        &self,
        leaf: &LeafPath,
    ) -> Result<Option<(String, Option<Expr>)>, AqlError> {
        Ok(self.fragment_program(leaf)?.map(|program| {
            let (jp, vars) = program.sql_text();
            (jp, jsonpath_vars(vars))
        }))
    }

    /// The leaf's fragment path, or `None` when the leaf addresses the whole
    /// anchor node.
    ///
    /// A step predicate becomes a filter on the step's member
    /// (`$.links[*] ? (@.archetype_node_id == $p0).target.value` — QUERY
    /// master03 §Node predicate / §Standard predicate); every compared value
    /// is a variable, never path text, and member names are lexer-restricted
    /// identifiers. An archetype constraint on a fragment step is plain
    /// equality on `archetype_node_id` — fragment objects are not `node` rows,
    /// so the subsumption columns do not exist there; an HRID compares as the
    /// written string.
    pub(super) fn fragment_program(
        &self,
        leaf: &LeafPath,
    ) -> Result<Option<FragmentPath>, AqlError> {
        if leaf.fragment.is_empty() {
            return Ok(None);
        }
        let text = |path: &[&str], op: CompOp, value: String| Condition {
            path: path.iter().map(|p| (*p).to_owned()).collect(),
            op,
            value: value.into(),
        };
        let mut steps = Vec::with_capacity(leaf.fragment.len());
        for step in &leaf.fragment {
            let mut filter = Vec::new();
            if let Some(pred) = &step.predicate {
                if let Some(a) = &pred.archetype {
                    let value = match a {
                        crate::aql::ir::ArchetypeConstraint::NodeCode(c)
                        | crate::aql::ir::ArchetypeConstraint::Archetype(c) => c.clone(),
                        crate::aql::ir::ArchetypeConstraint::Param(p) => self.param_str(p)?,
                    };
                    filter.push(text(&["archetype_node_id"], CompOp::Eq, value));
                }
                match &pred.name {
                    Some(crate::aql::ir::NameConstraint::Value(s)) => {
                        filter.push(text(&["name", "value"], CompOp::Eq, s.clone()));
                    }
                    Some(crate::aql::ir::NameConstraint::Param(p)) => {
                        filter.push(text(&["name", "value"], CompOp::Eq, self.param_str(p)?));
                    }
                    Some(crate::aql::ir::NameConstraint::TermCode { terminology, code }) => {
                        filter.push(text(
                            &["name", "defining_code", "code_string"],
                            CompOp::Eq,
                            code.clone(),
                        ));
                        filter.push(text(
                            &["name", "defining_code", "terminology_id", "value"],
                            CompOp::Eq,
                            terminology.clone(),
                        ));
                    }
                    None => {}
                }
                filter.extend(self.standard_conditions(&pred.standard)?);
            }
            steps.push(PathStep {
                member: step.name.clone(),
                // NOTE: PostgreSQL 18 docs "Strict and Lax Modes": lax mode matches a path
                // ending on an array once, so a list step names its elements explicitly.
                multi: step.multi_valued,
                filter,
            });
        }
        Ok(Some(FragmentPath { steps }))
    }

    /// Resolve a leaf's source to a node alias present in the FROM.
    pub(super) fn source_node(&self, sid: usize) -> Result<String, AqlError> {
        self.node_alias.get(&sid).cloned().ok_or_else(|| {
            SqlError::Unsupported("data path on a non-node source".to_owned()).into()
        })
    }

    // ── ORDER BY / paging ─────────────────────────────────────────────────────

    /// ORDER BY (QUERY master03 §ORDER BY): multi-key, ASC/DESC, Ordered types
    /// compared by ordered-magnitude via the key's own [`Coercion`], and a
    /// mixed-type leaf by the keys of `coerce::raw_order_modes`. Returns the
    /// window that orders as the statement does.
    ///
    /// With `hidden`, each sort key is also an output column of its own
    /// ([`super::ORDER_KEY_PREFIX`]) that the statement orders by, so a
    /// statement wrapped around this one orders by the same keys with no
    /// expression or bound value repeated; the keys come back with their
    /// direction.
    pub(super) fn build_order_by(
        &mut self,
        hidden: bool,
    ) -> Result<(WindowStatement, Vec<(String, bool)>), AqlError> {
        let mut window = WindowStatement::new();
        let mut keys = Vec::new();
        for key in self.ir.order_by.clone() {
            let OrderKey { path, ascending } = key;
            let order = if ascending { Order::Asc } else { Order::Desc };
            // PostgreSQL requires every ORDER BY expression of a SELECT
            // DISTINCT to appear in the select list, so a selected sort key
            // orders by its output column and an unselected one is a typed
            // reject — QUERY master03 §DISTINCT defines no semantics for it.
            if self.ir.distinct {
                let selected = self.ir.select.iter().position(
                    |c| matches!(&c.value, crate::aql::ir::SelectValue::Path(p) if *p == path),
                );
                match selected {
                    Some(i) => {
                        keys.push((format!("col{i}"), ascending));
                        let output = iden(&format!("col{i}"));
                        window.order_by(output.clone(), order.clone());
                        self.q.order_by(output, order);
                        continue;
                    }
                    None => {
                        return Err(AnalysisError::DistinctOrderByUnselected.into());
                    }
                }
            }
            // ORDER BY `e/ehr_id[/value]` sorts by the raw `ehr.id` column: a
            // UUID's canonical text form is fixed-length lowercase hex (BASE
            // base_types master05 §Basic Types — Uuid), so text and binary
            // order coincide and the index serves the sort without a per-row
            // cast. The projection path keeps the text cast.
            let exprs = if let PathTarget::Ehr {
                source,
                field: EhrField::EhrId | EhrField::Whole,
            } = &path
                && let Some(alias) = self.ehr_alias.get(&source.0).cloned()
            {
                vec![col(&alias, Ehr::Id)]
            } else {
                let coercion = order_coercion(&path);
                if coercion == Coercion::Raw {
                    raw_order_modes(target_types(&path))
                        .into_iter()
                        .map(|mode| self.value_expr(&path, mode))
                        .collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![self.value_expr(&path, ValueMode::Value(coercion))?]
                }
            };
            for expr in exprs {
                window.order_by_expr(expr.clone(), order.clone());
                if hidden {
                    let output = format!("{}{}", super::ORDER_KEY_PREFIX, keys.len());
                    self.q.expr_as(expr, iden(output.as_str()));
                    self.q.order_by(iden(output.as_str()), order.clone());
                    keys.push((output, ascending));
                } else {
                    self.q.order_by_expr(expr, order.clone());
                }
            }
        }
        Ok((window, keys))
    }

    /// LIMIT/OFFSET (QUERY master03 §LIMIT): the effective window is pre-composed
    /// by the service (AQL clause vs REST `fetch`/`offset`); bounds were checked
    /// at lowering.
    pub(super) fn build_paging(&mut self) {
        if let Some(limit) = self.ctx.limit
            && limit >= 0
        {
            self.q.limit(u64::try_from(limit).unwrap_or(u64::MAX));
        }
        if let Some(offset) = self.ctx.offset
            && offset > 0
        {
            self.q.offset(u64::try_from(offset).unwrap_or(0));
        }
    }
}

// ── fragment reads ──────────────────────────────────────────────────────────

/// A typed value column, as a fast path reads it.
#[derive(Clone, Copy)]
enum TypedColumn {
    /// `value_num`.
    Num,
    /// `value_text`.
    Text,
    /// `value_text` as a JSON boolean (a `DV_BOOLEAN`).
    Flag,
    /// `value_code`.
    Code,
    /// `value_terminology`.
    Terminology,
}

/// The typed columns that hold the scalar a fragment path addresses, per
/// value type, for the paths into an `ELEMENT` value the typed value columns
/// rebuild (`crate::storage::slim::TypedValue`); empty for any other path.
fn typed_reads(path: &[&str]) -> Vec<(&'static [&'static str], TypedColumn)> {
    use crate::storage::slim::STRING_VALUED;
    const TEXT_VALUED: [&str; 8] = [
        STRING_VALUED[0],
        STRING_VALUED[1],
        STRING_VALUED[2],
        STRING_VALUED[3],
        STRING_VALUED[4],
        STRING_VALUED[5],
        STRING_VALUED[6],
        "DV_CODED_TEXT",
    ];
    match path {
        ["value", "magnitude"] => vec![(&["DV_QUANTITY", "DV_COUNT"], TypedColumn::Num)],
        ["value", "units"] => vec![(&["DV_QUANTITY"], TypedColumn::Text)],
        ["value", "value"] => vec![
            (&TEXT_VALUED, TypedColumn::Text),
            (&["DV_ORDINAL"], TypedColumn::Num),
            (&["DV_BOOLEAN"], TypedColumn::Flag),
        ],
        ["value", "id"] => vec![(&["DV_IDENTIFIER"], TypedColumn::Text)],
        ["value", "defining_code", "code_string"] => {
            vec![(&["DV_CODED_TEXT"], TypedColumn::Code)]
        }
        ["value", "defining_code", "terminology_id", "value"] => {
            vec![(&["DV_CODED_TEXT"], TypedColumn::Terminology)]
        }
        ["value", "symbol", "value"] => vec![(&["DV_ORDINAL"], TypedColumn::Text)],
        ["value", "symbol", "defining_code", "code_string"] => {
            vec![(&["DV_ORDINAL"], TypedColumn::Code)]
        }
        _ => Vec::new(),
    }
}

/// Reads `leaf`'s fragment path `jp` off the node row `alias` as the jsonb
/// the stored fragment would have answered.
///
/// A path to one scalar of an `ELEMENT` value reads the typed column directly
/// on a row that has typed columns, and the stored `data` on one that does
/// not ([`typed_reads`]); every other path reads through
/// [`fragment_source`]. Either way the result is the same jsonb. No openEHR
/// spec governs storage: our own design.
/// With `presence`, a whole-object read (no fragment path) yields a jsonb
/// that is non-`NULL` exactly when the node row is there, which is all a
/// plain `COUNT` asks of it, instead of rebuilding the fragment.
fn fragment_read(
    alias: &str,
    leaf: &LeafPath,
    jp: Option<&str>,
    vars: Option<Expr>,
    presence: bool,
    (root, refs): (Option<&str>, Option<&FolderRefs>),
) -> Expr {
    if presence && jp.is_none() {
        return to_jsonb(col(alias, Node::Num));
    }
    let names: Vec<&str> = leaf.fragment.iter().map(|s| s.name.as_str()).collect();
    if names == [SUBJECT_IS_SELF] {
        return subject_is_self(alias);
    }
    let first = names.first().copied().unwrap_or_default();
    let plain = leaf.fragment.iter().all(|step| step.predicate.is_none());
    if let (Some(path), true, Some(read)) = (jp, plain, compact_read(alias, &names, root)) {
        // The marker says the row holds the scalar in its compact form; the
        // stored fragment answers otherwise.
        return Expr::cust_with_exprs(
            "CASE WHEN $1 THEN $2 ELSE $3 END",
            [
                read.marker,
                read.value,
                extract_base(super::expr::member_data(alias, first), Some(path), vars),
            ],
        );
    }
    if let (Some(path), true, Some((member, column))) =
        (jp, plain, super::expr::column_read(alias, &names))
    {
        // The stored fragment answers when it still carries the member; the
        // row's column answers when the member was left out for it.
        return Expr::cust_with_exprs(
            "CASE WHEN ($1 -> $2) IS NULL THEN to_jsonb($3) ELSE $4 END",
            [
                super::expr::member_data(alias, first),
                Expr::val(member),
                column,
                extract_base(super::expr::member_data(alias, first), Some(path), vars),
            ],
        );
    }
    let reads = typed_reads(&names);
    let Some(path) = jp
        .filter(|_| !reads.is_empty() && leaf.fragment.iter().all(|step| step.predicate.is_none()))
    else {
        return extract_base(fragment_source(alias, jp, root, refs), jp, vars);
    };
    let value_type = || col(alias, Node::ValueType);
    let mut case = sea_query::CaseStatement::new().case(
        value_type().is_null(),
        extract_base(super::expr::member_data(alias, first), Some(path), vars),
    );
    for (types, column) in reads {
        let read = match column {
            TypedColumn::Num => to_jsonb(col(alias, Node::ValueNum)),
            TypedColumn::Text => to_jsonb(col(alias, Node::ValueText)),
            TypedColumn::Flag => to_jsonb(cast(col(alias, Node::ValueText), "boolean")),
            TypedColumn::Code => to_jsonb(col(alias, Node::ValueCode)),
            TypedColumn::Terminology => to_jsonb(col(alias, Node::ValueTerminology)),
        };
        case = case.case(value_type().is_in(types.iter().copied()), read);
    }
    case.into()
}

// ── VERSION / EHR fields ────────────────────────────────────────────────────

/// The typed SQL for an EHR attribute (`ehr_id/value`, `time_created`,
/// `system_id`). RM 1.2.0 `EHR` (`docs/specs/openehr/RM/docs/ehr/`).
pub(super) fn ehr_field_expr(alias: &str, field: EhrField, system_id: &str) -> Expr {
    match field {
        EhrField::EhrId | EhrField::Whole => cast(col(alias, Ehr::Id), "text"),
        EhrField::TimeCreated => col(alias, Ehr::TimeCreated),
        EhrField::SystemId => Expr::val(system_id.to_owned()),
    }
}

/// AND-combine a lowered condition list, `None` for an absent/empty list.
fn all_of(conds: Option<Vec<Expr>>) -> Option<Expr> {
    conds.and_then(|c| c.into_iter().reduce(sea_query::ExprTrait::and))
}

/// Adds the set-returning `jsonb_path_query(<data>, '<jp>'::jsonpath[, vars])`
/// to the subquery's FROM and returns the per-match item reference.
///
/// The call is implicitly LATERAL (a FROM function may reference columns of
/// preceding FROM items — PostgreSQL docs §7.2.1.5 LATERAL Subqueries), and
/// for a scalar-returning function the table alias doubles as the column name
/// (§7.2.1.4 Table Functions).
pub(super) fn fragment_items(
    sub: &mut sea_query::SelectStatement,
    data: Expr,
    jp: &str,
    vars: Option<Expr>,
    n: usize,
) -> Expr {
    let alias = format!("f{n}");
    let mut func = sea_query::Func::cust(iden("jsonb_path_query"))
        .arg(data)
        .arg(cast(Expr::val(jp.to_owned()), "jsonpath"));
    if let Some(vars) = vars {
        func = func.arg(vars);
    }
    sub.from_function(func, iden(alias.as_str()));
    derived_col(&alias, &alias)
}

/// The per-row walk over every data item a path selects
/// ([`Builder::leaf_items`]).
pub(super) struct ItemWalk {
    /// The correlated subquery, FROM and WHERE only.
    pub(super) sub: sea_query::SelectStatement,
    /// The coerced value of one item.
    pub(super) item: Expr,
    /// The binding of each walked step to the item's own node, in step order.
    pub(super) bindings: Vec<super::StepBinding>,
}

/// Whether `leaf` is the template id of a `COMPOSITION` root, which a text
/// comparison reads off `version.template_id` ([`Builder::data_leaf_expr`]).
pub(super) fn version_template_leaf(ir: &QueryIr, leaf: &LeafPath) -> bool {
    leaf.anchor.is_empty()
        && leaf.root_predicate.is_none()
        && leaf.fragment.iter().all(|s| s.predicate.is_none())
        && leaf
            .fragment
            .iter()
            .map(|s| s.name.as_str())
            .eq(crate::aql::constraints::TEMPLATE_PATH)
        && matches!(ir.sources.get(leaf.source.0),
            Some(Source::Rm(r)) if r.rm_type.names() == ["COMPOSITION"])
}

/// The promoted column `leaf` reads in `mode` ([`Builder::promoted_leaf_expr`]), or `None`.
pub(super) fn promoted_column(ir: &QueryIr, leaf: &LeafPath, mode: ValueMode) -> Option<Node> {
    let ValueMode::Value(coercion) = mode else {
        return None;
    };
    // The source must be an RM versioned-object root bound to a single
    // rm_type, so its node rows are exactly the `num = 0` root the column
    // is populated on.
    let Some(Source::Rm(r)) = ir.sources.get(leaf.source.0) else {
        return None;
    };
    if !r.rm_type.is_singleton() {
        return None;
    }
    let rm_type = r.rm_type.names().first()?.as_str();
    // A promoted column carries no predicate context, so any predicate on the
    // path rules the substitution out.
    if leaf.root_predicate.is_some()
        || leaf.anchor.iter().any(|s| s.predicate.is_some())
        || leaf.fragment.iter().any(|s| s.predicate.is_some())
    {
        return None;
    }
    let path: Vec<&str> = leaf
        .anchor
        .iter()
        .map(|s| s.attribute.as_str())
        .chain(leaf.fragment.iter().map(|s| s.name.as_str()))
        .collect();
    let entry = PROMOTED_LEAVES
        .iter()
        .find(|p| p.rm_type == rm_type && p.path == path.as_slice())?;
    let compatible = match entry.kind {
        PromotedKind::Timestamp => coercion == Coercion::Temporal,
    };
    if !compatible {
        return None;
    }
    Some(entry.column)
}
