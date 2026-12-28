// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! FROM-clause + containment lowering (QUERY master03 §Class expressions,
//! §Containment, §VERSION sources); the EHR scope and the population gate are
//! [`super::scope`].
//!
//! No openEHR spec governs the join mechanics — this is our own design: the FROM containment tree becomes a **cross
//! join of table aliases + typed WHERE conditions** (the planner folds
//! cross-join+filter into joins). Each RM source that roots a versioned object
//! gets a `node` + `version` (+ `audit`) alias; content sources contained
//! within it share the `version` and join on the STRICT nested-set interval
//! (`a.num < num AND num <= a.num_cap`, same `(vo_id, sys_version)`): QUERY
//! master03 §Containment makes the left operand "the parent object" of the
//! right, and no node is its own parent. `EHR` sources join VO roots via
//! `ehr_id`; `VERSION` sources share the contained VO's `version`. `AND`
//! containment is a join; `OR` and `NOT CONTAINS` are disjunctive / anti-join
//! correlated `EXISTS` filters (QUERY master03 §Containment — boolean
//! `AND`/`OR`, `NOT`).
//!
//! A variable declared inside an `OR` branch and read by an identified path is
//! additionally LEFT-bound under the shared anchor ([`Builder::left_bind`]):
//! one row per matching node, a `NULL` binding where its branch did not match,
//! so a row never carries a value from a branch that did not hold. A branch
//! that is its own versioned object (under an `EHR`, or referenced from a
//! `FOLDER`) binds its node together with its version row, in the scope the
//! same object would have outside the `OR` ([`Builder::bind_versioned_branch`]).
//! QUERY master03 §Variables lets any FROM variable be read and is silent on the
//! row shape of a disjunction, so that shape is our own design.

use sea_query::{Asterisk, Expr, ExprTrait as _, JoinType, Query, SelectStatement};

use crate::aql::compared::{Compared, PredicatePath};
use crate::aql::error::{AqlError, AqlFeatureError, SqlError};
use crate::aql::ir::{
    Bind, Contained, ContainsTree, EhrConstraint, Link, NodeConstraint, Operand, PathTarget,
    QueryIr, RmSource, Source, SourceId, VersionScope,
};
use crate::db::iden::{CommitAudit, Ehr, Node, VersionRow};

use super::contained::contained_rows;
use super::expr::{any_of, col, hot, iden, type_cond};
use super::head::{HeadPlacement, bind_head, is_root_only, node_key, trunk_head_version};
use super::version_source::VersionContent;
use super::{Builder, VoGroup};

/// The correlation anchor for an `OR` / `NOT CONTAINS` `EXISTS` subquery.
pub(super) enum ExistsAnchor {
    /// Interval-anchored inside a node subtree of a shared versioned object:
    /// a strict descendant of the parent ([`strict_descendant`]).
    /// Carries the anchor operand's resolved types so the edge classifier can
    /// decide the join shape.
    Vo(String, crate::aql::ir::TypeSet),
    /// Contained in an EHR as its own versioned object: `ehr_id` join + version
    /// scope.
    Ehr(String),
    /// Below the root, of the types `.2`, of the version row `.0` whose node
    /// rows are keyed `.1`, when the statement binds no root node row (#7554).
    Version(String, Expr, crate::aql::ir::TypeSet),
    /// Content of the version row a `VERSION` operand binds.
    Content(VersionContent),
}

/// How a `CONTAINS` edge renders in SQL, decided from the RM relationship
/// between the parent and child operand types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EdgeKind {
    /// Content inside the parent's own node subtree: same `(vo_id,
    /// sys_version)`, strict interval join. The child shares the parent's
    /// version group.
    Structural,
    /// `FOLDER CONTAINS <versioned object>`: reference resolution through
    /// `FOLDER.items` `OBJECT_REF`s, transitively over the folder subtree (RM
    /// common master05 — folders hold *references* to versioned objects; RM
    /// ehr master04 §Folders). The child opens its own version group.
    FolderItems,
    /// `FOLDER CONTAINS FOLDER`: the union of the by-value `folders` nesting
    /// (a strict descendant interval, as every structural edge) and an items-referenced `VERSIONED_FOLDER`'s folder
    /// rows (RM common master05: `items` references name versioned objects
    /// "logically in this folder", with no target-type restriction — the same
    /// ground as `FolderItems`, one reference hop). The child opens its own
    /// version group either way.
    FolderChild,
}

/// Classifies a `CONTAINS` edge, or refuses a pair the RM defines no
/// containment for.
pub(super) fn classify_edge(
    parent: &crate::aql::ir::TypeSet,
    child: &crate::aql::ir::TypeSet,
) -> Result<EdgeKind, AqlError> {
    let child_is_vo_root = !child.is_empty() && child.names().iter().all(|t| is_vo_root_type(t));
    if !child_is_vo_root {
        return Ok(EdgeKind::Structural);
    }
    let parent_all_folder = !parent.is_empty() && parent.names().iter().all(|t| t == "FOLDER");
    let child_all_folder = child.names().iter().all(|t| t == "FOLDER");
    let child_no_folder = !child.names().iter().any(|t| t == "FOLDER");
    match (parent_all_folder, child_all_folder, child_no_folder) {
        (true, true, _) => Ok(EdgeKind::FolderChild),
        (true, _, true) => Ok(EdgeKind::FolderItems),
        _ => Err(AqlFeatureError::UnsupportedContainment(
            parent.names().join("|"),
            child.names().join("|"),
        )
        .into()),
    }
}

/// The `FOLDER.items` reference-resolution correlation: some folder
/// row in the parent's subtree (the parent row itself included — transitive
/// containment) carries an `items` `OBJECT_REF` whose uid root equals the
/// child's versioned-object id. The ref uid is compared as TEXT against the
/// child's `vo_id`, taking the segment before `::` (an `OBJECT_VERSION_ID`
/// still names its object root — the same resolution the directory commit
/// validator performs), so a malformed or foreign ref yields no match rather
/// than a cast error.
pub(super) fn folder_items_exists(parent_node: &str, child_node: &str) -> Expr {
    let sf = format!("{parent_node}_items_sf");
    let mut sub = Query::select();
    sub.expr(Expr::val(1));
    sub.from_as(Node::Table, iden(sf.as_str()));
    sub.and_where(hot(&sf, Node::Tier));
    sub.and_where(col(&sf, Node::VoId).eq(col(parent_node, Node::VoId)));
    sub.and_where(col(&sf, Node::SysVersion).eq(col(parent_node, Node::SysVersion)));
    sub.and_where(
        col(&sf, Node::Num).between(col(parent_node, Node::Num), col(parent_node, Node::NumCap)),
    );
    sub.and_where(col(&sf, Node::RmType).eq(Expr::val("FOLDER")));
    sub.and_where(Expr::cust_with_exprs(
        "EXISTS (SELECT 1 FROM jsonb_array_elements(COALESCE($1 -> 'items', '[]'::jsonb)) AS item \
         WHERE split_part(item.value #>> '{id,value}', '::', 1) = ($2)::text)",
        [
            super::expr::member_data(&sf, "items"),
            col(child_node, Node::VoId),
        ],
    ));
    Expr::exists(sub)
}

/// The union edge of a `FOLDER` below a `FOLDER` ([`EdgeKind::FolderChild`]): a
/// by-value strict descendant of the parent's own tree, or any folder row of an
/// items-referenced `VERSIONED_FOLDER`.
pub(super) fn folder_child(child: &str, parent: &str) -> Expr {
    strict_descendant(child, parent).or(folder_items_exists(parent, child))
}

/// The research objection is not standing on this `ehr` alias.
///
/// GDPR Art. 21(6) gives the subject a right to object to processing "for
/// scientific or historical research purposes or statistical purposes pursuant
/// to Article 89(1)" unless the controller has a public-interest ground
/// (`docs/law/eu/gdpr/text.html`), and a full-population query is the surface
/// a secondary-use consumer reads this repository through. So an objected EHR
/// leaves the population, while a query that names its `ehr_id` — a clinician
/// reading the record for care — is untouched, because the objection reaches
/// research processing and not the care record. The controller's recorded
/// override is the second column: while `research_objection_ground` is set,
/// the EHR is in the population again and the ground says on whose authority.
/// No openEHR spec governs the objection — our own design/extension.
pub(super) fn research_objection_clear(ehr_alias: &str) -> Expr {
    col(ehr_alias, Ehr::ResearchObjectedAt).is_null().or(col(
        ehr_alias,
        Ehr::ResearchObjectionGround,
    )
    .is_not_null())
}

/// Whether `child` is a STRICT nested-set descendant of `parent` within one
/// stored version: same `(vo_id, sys_version)`, `parent.num < num <=
/// parent.num_cap`.
///
/// QUERY master03 §Containment: the left-hand operand "is the parent object of
/// the right-hand operand". We read that as transitive over the subtree (a
/// descendant at any depth is contained), and since a node is not its own
/// parent, the interval excludes the node itself.
pub(super) fn strict_descendant(child: &str, parent: &str) -> Expr {
    col(child, Node::VoId)
        .eq(col(parent, Node::VoId))
        .and(col(child, Node::SysVersion).eq(col(parent, Node::SysVersion)))
        .and(col(child, Node::Num).gt(col(parent, Node::Num)))
        .and(col(child, Node::Num).lte(col(parent, Node::NumCap)))
}

/// [`strict_descendant`] of a parent the FROM clause binds as its version's
/// root: a class [`is_root_only`] names, pinned to `num = 0` by
/// [`Builder::emit_rm`].
///
/// The root's interval holds its whole tree, so a strict descendant is any
/// other row of the same `(vo_id, sys_version)`: `num > 0`, which the planner
/// prices from the `num` histogram (#4944). No openEHR spec governs the SQL
/// form of containment: our own design.
fn descendant_in_from(child: &str, parent: &str, parent_types: &crate::aql::ir::TypeSet) -> Expr {
    if !is_root_only(parent_types) {
        return strict_descendant(child, parent);
    }
    col(child, Node::VoId)
        .eq(col(parent, Node::VoId))
        .and(col(child, Node::SysVersion).eq(col(parent, Node::SysVersion)))
        .and(col(child, Node::Num).gt(0))
}

/// Whether `child` is the node an attribute step `attribute` reaches from
/// `parent`: a strict descendant whose structure parent IS `parent` and whose
/// stored step under it is exactly that attribute (the codec writes
/// `<attribute>[<index>].`).
///
/// BASE `architecture_overview/master11-paths.adoc` §Basic Syntax: a path
/// "select\[s\] the object which is the value of the final attribute name in the
/// path, when going from some starting point in the tree and following
/// attribute names given in the path", so each step is one attribute of the
/// previous object, never the object itself and never a deeper descendant or
/// a sibling attribute of the same type (`OBSERVATION.data` versus
/// `OBSERVATION.state`). Attribute names reach here from the RM model, so the
/// escaped regular expression is a plain literal match.
pub(super) fn attribute_child(child: &str, parent: &str, attribute: &str) -> Expr {
    let pattern = format!("^{}[0-9]*\\.$", regex::escape(attribute));
    strict_descendant(child, parent)
        .and(col(child, Node::ParentNum).eq(col(parent, Node::Num)))
        .and(Expr::cust_with_exprs(
            "$1 ~ $2",
            [col(child, Node::Path), Expr::val(pattern)],
        ))
}

/// How a left binding ([`Builder::left_bind`]) reaches its nodes from the
/// parent.
#[derive(Debug, Clone, Copy)]
pub(super) enum BoundEdge<'a> {
    /// One attribute step of an identified path ([`attribute_child`]).
    Attribute(&'a str),
    /// A `CONTAINS` operand anywhere in the parent's subtree
    /// ([`strict_descendant`]).
    Descendant,
}

/// The sources some identified path of the query reads.
pub(super) fn referenced_sources(ir: &QueryIr) -> std::collections::BTreeSet<usize> {
    let mut out = std::collections::BTreeSet::new();
    ir.for_each_path(&mut |t| {
        out.insert(match t {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => leaf.source.0,
            PathTarget::Version { source, .. } | PathTarget::Ehr { source, .. } => source.0,
        });
    });
    out
}

/// The parent an `OR` branch binds under ([`Builder::bind_branch`]).
#[derive(Debug, Clone)]
pub(super) enum BranchParent {
    /// A node of a versioned-object group (a shared COMPOSITION, a FOLDER).
    Group(VoGroup),
    /// The `ehr` alias of an EHR source: the branch operand is a node of any
    /// versioned object of that EHR.
    Ehr(String),
    /// The version row a `VERSION` of the branch binds.
    Content(VersionContent),
}

impl BranchParent {
    /// The `EXISTS` anchor the containment filters of the branch correlate to.
    pub(super) fn exists_anchor(&self) -> ExistsAnchor {
        match self {
            Self::Group(g) => ExistsAnchor::Vo(g.node.clone(), g.types.clone()),
            Self::Ehr(e) => ExistsAnchor::Ehr(e.clone()),
            Self::Content(held) => ExistsAnchor::Content(held.clone()),
        }
    }
}

/// The relation a left binding ([`Builder::left_bind_rows`]) draws its rows
/// from.
#[derive(Debug, Clone)]
pub(super) enum BoundTable {
    /// `node` rows, in document order.
    Node,
    /// `version` rows (a binding of at most one row per outer row).
    Version,
    /// The commit audit of a bound version row.
    Audit,
    /// The node rows of the subtree array of this alias
    /// ([`Builder::subtree`]), on the streaming shape.
    Subtree(String),
}

/// The variable of the first source in `tree` (nested containment included)
/// that `referenced` names, if any.
pub(super) fn first_referenced_var(
    ir: &QueryIr,
    tree: &ContainsTree,
    referenced: &std::collections::BTreeSet<usize>,
) -> Option<String> {
    match tree {
        ContainsTree::And(a, b) | ContainsTree::Or(a, b) => first_referenced_var(ir, a, referenced)
            .or_else(|| first_referenced_var(ir, b, referenced)),
        ContainsTree::Operand { source, contained } => {
            let own = referenced
                .contains(&source.0)
                .then(|| ir.sources.get(source.0).and_then(Source::var))
                .flatten()
                .map(str::to_owned);
            own.or_else(|| {
                contained
                    .as_deref()
                    .and_then(|c| first_referenced_var(ir, &c.tree, referenced))
            })
        }
    }
}

/// Refuses a query reading a variable declared under `NOT CONTAINS`.
///
/// QUERY master03 §Containment: `NOT CONTAINS` expresses "the absence of any
/// containment relationship between a parent and potential child items", so a
/// variable declared there names an object no matching row holds and no path
/// through it has a value.
///
/// # Errors
/// [`AqlFeatureError::NegatedContainmentVariable`] naming the variable.
pub(super) fn refuse_negated_reads(ir: &QueryIr) -> Result<(), AqlError> {
    fn walk(
        ir: &QueryIr,
        tree: &ContainsTree,
        referenced: &std::collections::BTreeSet<usize>,
    ) -> Result<(), AqlError> {
        match tree {
            ContainsTree::And(a, b) | ContainsTree::Or(a, b) => {
                walk(ir, a, referenced)?;
                walk(ir, b, referenced)
            }
            ContainsTree::Operand { contained, .. } => match contained.as_deref() {
                Some(Contained {
                    link: Link::NotContains,
                    tree,
                }) => match first_referenced_var(ir, tree, referenced) {
                    Some(var) => Err(AqlFeatureError::NegatedContainmentVariable(var).into()),
                    None => Ok(()),
                },
                Some(Contained { tree, .. }) => walk(ir, tree, referenced),
                None => Ok(()),
            },
        }
    }
    walk(ir, &ir.contains, &referenced_sources(ir))
}

impl Builder<'_> {
    // ── FROM / containment ────────────────────────────────────────────────────

    pub(super) fn build_from(&mut self, tree: &ContainsTree) -> Result<(), AqlError> {
        self.walk(tree, None, None)?;
        Ok(())
    }

    /// The single-source node conditions of an RM source (type, archetype,
    /// name, standard predicates) — the one implementation the flat walk,
    /// the `EXISTS` builder, and the streaming laterals all share.
    pub(super) fn rm_conds(&self, alias: &str, r: &RmSource) -> Result<Vec<Expr>, AqlError> {
        let mut out = Vec::new();
        if let Some(cond) = type_cond(alias, &r.rm_type)? {
            out.push(cond);
        }
        out.extend(self.source_conds(alias, r)?);
        Ok(out)
    }

    pub(super) fn walk(
        &mut self,
        tree: &ContainsTree,
        ehr: Option<&str>,
        vo: Option<VoGroup>,
    ) -> Result<Option<VoGroup>, AqlError> {
        match tree {
            ContainsTree::And(a, b) => {
                let g = self.walk(a, ehr, vo.clone())?;
                self.walk(b, ehr, vo)?;
                Ok(g)
            }
            ContainsTree::Or(a, b) => self.walk_or(a, b, ehr, vo.as_ref()),
            ContainsTree::Operand { source, contained } => {
                self.walk_operand(source.0, contained.as_deref(), ehr, vo)
            }
        }
    }

    /// Lowers OR-containment (QUERY master03 §Containment — "Logical operators
    /// AND and OR").
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for a top-level `OR` with no enclosing object
    /// (there is no row scope to correlate to); plus the branch lowerings.
    fn walk_or(
        &mut self,
        a: &ContainsTree,
        b: &ContainsTree,
        ehr: Option<&str>,
        vo: Option<&VoGroup>,
    ) -> Result<Option<VoGroup>, AqlError> {
        let parent = match (vo, ehr) {
            (Some(g), _) => BranchParent::Group(g.clone()),
            (None, Some(e)) => {
                self.ehrs_under_or.insert(e.to_owned());
                BranchParent::Ehr(e.to_owned())
            }
            (None, None) => {
                return Err(SqlError::Unsupported(
                    "OR at the top of the FROM tree without a containing object".to_owned(),
                )
                .into());
            }
        };
        self.walk_either(&parent, a, b, ehr)?;
        Ok(None)
    }

    /// Keeps the rows whose `parent` contains `a` or `b`, and left-binds the
    /// operands a path reads.
    ///
    /// # Errors
    /// The branch lowerings.
    pub(super) fn walk_either(
        &mut self,
        parent: &BranchParent,
        a: &ContainsTree,
        b: &ContainsTree,
        ehr: Option<&str>,
    ) -> Result<(), AqlError> {
        let anchor = parent.exists_anchor();
        let left = self.contained_exists(&anchor, a)?;
        let right = self.contained_exists(&anchor, b)?;
        self.q.and_where(left.or(right));
        let referenced = referenced_sources(self.ir);
        self.bind_branch(parent, a, &[], &referenced, ehr)?;
        self.bind_branch(parent, b, &[], &referenced, ehr)
    }

    /// Left-binds every operand of the `OR` branch `tree` whose subtree holds
    /// a variable an identified path reads, under the branch's `parent`.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for an operand that is no RM class, plus the
    /// edge classification and the condition lowerings.
    pub(super) fn bind_branch(
        &mut self,
        parent: &BranchParent,
        tree: &ContainsTree,
        siblings: &[Expr],
        referenced: &std::collections::BTreeSet<usize>,
        ehr: Option<&str>,
    ) -> Result<(), AqlError> {
        if first_referenced_var(self.ir, tree, referenced).is_none() {
            return Ok(());
        }
        let anchor = parent.exists_anchor();
        match tree {
            ContainsTree::Or(a, b) => {
                self.bind_branch(parent, a, siblings, referenced, ehr)?;
                self.bind_branch(parent, b, siblings, referenced, ehr)
            }
            ContainsTree::And(a, b) => {
                let needs_b = self.contained_exists(&anchor, b)?;
                let needs_a = self.contained_exists(&anchor, a)?;
                let mut for_a = siblings.to_vec();
                for_a.push(needs_b);
                let mut for_b = siblings.to_vec();
                for_b.push(needs_a);
                self.bind_branch(parent, a, &for_a, referenced, ehr)?;
                self.bind_branch(parent, b, &for_b, referenced, ehr)
            }
            ContainsTree::Operand { source, contained } => {
                let sid = source.0;
                let contained = contained.as_deref();
                let r = match self.ir.sources.get(sid) {
                    Some(Source::Rm(r)) => r.clone(),
                    Some(Source::Version(_)) => {
                        self.bind_version_branch(
                            parent, sid, contained, siblings, referenced, ehr,
                        )?;
                        return Ok(());
                    }
                    Some(Source::Ehr(_)) | None => return Err(not_contained()),
                };
                let group = match parent {
                    BranchParent::Group(g)
                        if classify_edge(&g.types, &r.rm_type)? == EdgeKind::Structural =>
                    {
                        let siblings = siblings.to_vec();
                        let alias =
                            self.left_bind(&g.node, BoundEdge::Descendant, |b, inner| {
                                let mut conds = b.rm_conds(inner, &r)?;
                                conds.extend(siblings);
                                let below = ExistsAnchor::Vo(inner.to_owned(), r.rm_type.clone());
                                conds.extend(b.nested_condition(&below, contained)?);
                                Ok(conds)
                            })?;
                        self.node_alias.insert(sid, alias.clone());
                        VoGroup {
                            node: alias,
                            vo: g.vo.clone(),
                            types: r.rm_type.clone(),
                        }
                    }
                    BranchParent::Group(_) | BranchParent::Ehr(_) => {
                        self.bind_versioned_branch(&anchor, sid, &r, siblings, contained, ehr)?
                    }
                    BranchParent::Content(held) => {
                        self.bind_content(held, sid, &r, siblings, contained)?
                    }
                };
                if let Some(Contained {
                    link: Link::Contains,
                    tree: nested,
                }) = contained
                {
                    self.bind_branch(&BranchParent::Group(group), nested, &[], referenced, ehr)?;
                }
                Ok(())
            }
        }
    }

    /// The condition an operand's own nested `[NOT] CONTAINS` puts on the
    /// object `anchor` stands for, if it carries one.
    ///
    /// # Errors
    /// The containment lowerings of [`Self::contained_exists`].
    pub(super) fn nested_condition(
        &mut self,
        anchor: &ExistsAnchor,
        contained: Option<&Contained>,
    ) -> Result<Option<Expr>, AqlError> {
        let Some(c) = contained else {
            return Ok(None);
        };
        let nested = self.contained_exists(anchor, &c.tree)?;
        Ok(Some(match c.link {
            Link::Contains => nested,
            Link::NotContains => nested.not(),
        }))
    }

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
    fn bind_versioned_branch(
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
            if let VersionScope::Predicate(p) = &r.scope {
                on.push(b.version_cond(inner, p)?);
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

    /// Left-binds the nodes reached from `parent` over `edge` that also meet
    /// `conds`, and returns the alias whose columns are those of `node`.
    ///
    /// The binding yields one row per matching node and a
    /// single all-`NULL` row when none matches, so it multiplies rows without
    /// ever removing one. `conds` builds its conditions over the inner node
    /// alias it is handed. On the streaming shape the binding is a
    /// `LEFT JOIN LATERAL` behind the `OFFSET 0` fence; on the flat shape, whose
    /// comma-separated FROM list a join could not reference, it is a `LATERAL`
    /// subquery item of that list over a one-row left join, behind the same
    /// fence (PostgreSQL 18 §7.2.1.5 LATERAL Subqueries). No openEHR spec
    /// governs the join mechanics — our own design.
    ///
    /// # Errors
    /// Whatever `conds` returns.
    pub(super) fn left_bind(
        &mut self,
        parent: &str,
        edge: BoundEdge<'_>,
        conds: impl FnOnce(&mut Self, &str) -> Result<Vec<Expr>, AqlError>,
    ) -> Result<String, AqlError> {
        let table = match self.named.subtrees.get(parent) {
            Some(rows) if self.streaming => BoundTable::Subtree(rows.clone()),
            _ => BoundTable::Node,
        };
        let subtree = match &table {
            BoundTable::Subtree(rows) => Some(rows.clone()),
            _ => None,
        };
        let alias = self.left_bind_rows(table, |b, inner| {
            let edge = match edge {
                BoundEdge::Attribute(attribute) => attribute_child(inner, parent, attribute),
                BoundEdge::Descendant => strict_descendant(inner, parent),
            };
            let mut on = vec![hot(inner, Node::Tier), edge];
            on.extend(conds(b, inner)?);
            Ok(on)
        })?;
        if let Some(rows) = subtree {
            self.named.subtrees.insert(alias.clone(), rows);
        }
        Ok(alias)
    }

    /// Left-binds the rows of `table` that meet every condition `conds` builds
    /// over the inner alias it is handed, and returns the alias whose columns
    /// are those of `table`.
    ///
    /// # Errors
    /// Whatever `conds` returns.
    pub(super) fn left_bind_rows(
        &mut self,
        table: BoundTable,
        conds: impl FnOnce(&mut Self, &str) -> Result<Vec<Expr>, AqlError>,
    ) -> Result<String, AqlError> {
        let alias = format!("b{}", self.next_ctr());
        let inner = format!("{alias}_n");
        let on = conds(self, &inner)?
            .into_iter()
            .reduce(sea_query::ExprTrait::and)
            .unwrap_or_else(|| Expr::val(true));
        if self.streaming {
            let sub = match table {
                BoundTable::Node => super::defer::bound_rows(Node::Table, &inner, on),
                BoundTable::Version => super::defer::bound_rows(VersionRow::Table, &inner, on),
                BoundTable::Audit => super::defer::bound_rows(CommitAudit::Table, &inner, on),
                BoundTable::Subtree(rows) => {
                    let mut sub = Query::select();
                    sub.column((iden(inner.as_str()), Asterisk))
                        .from_function(super::stream::subtree_rows(&rows), iden(inner.as_str()))
                        .and_where(on);
                    sub
                }
            };
            self.q.join_lateral(
                JoinType::LeftJoin,
                sub,
                iden(alias.as_str()),
                Expr::val(true),
            );
        } else {
            self.q.from_function(
                binding_rows(&table, &alias, &inner, on),
                iden(alias.as_str()),
            );
        }
        Ok(alias)
    }

    /// Lowers one containment operand: the source it names plus the edge it
    /// carries.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] when the operand names an unknown source, or
    /// from the per-source lowerings.
    fn walk_operand(
        &mut self,
        sid: usize,
        contained: Option<&Contained>,
        ehr: Option<&str>,
        vo: Option<VoGroup>,
    ) -> Result<Option<VoGroup>, AqlError> {
        match self.ir.sources.get(sid) {
            Some(Source::Version(_)) => self.walk_version_source(sid, contained, ehr, vo, false),
            Some(Source::Ehr(e)) => {
                let alias = format!("e{sid}");
                self.q.from_as(Ehr::Table, iden(alias.as_str()));
                self.ehr_alias.insert(sid, alias.clone());
                for cond in self.ehr_conds(e.id, &e.constraint)? {
                    self.q.and_where(cond);
                }
                if let Some(c) = contained {
                    self.contained_edge(c, Some(&alias), None)?;
                }
                Ok(None)
            }
            Some(Source::Rm(r)) => {
                let r = r.clone();
                let group = self.emit_rm(sid, &r, ehr, vo.as_ref())?;
                if let Some(c) = contained {
                    self.contained_edge(c, ehr, Some(group.clone()))?;
                }
                Ok(Some(group))
            }
            None => Err(SqlError::Unsupported(
                "containment operand names an unknown source".to_owned(),
            )
            .into()),
        }
    }

    pub(super) fn contained_edge(
        &mut self,
        c: &Contained,
        ehr: Option<&str>,
        vo: Option<VoGroup>,
    ) -> Result<(), AqlError> {
        match c.link {
            Link::Contains => {
                self.walk(&c.tree, ehr, vo)?;
                Ok(())
            }
            Link::NotContains => {
                // NOTE: QUERY master03 §Containment: `NOT CONTAINS` is "the absence of any
                // containment relationship between a parent and potential child items", the EHR included.
                let anchor = match (vo, ehr) {
                    (Some(parent), _) => ExistsAnchor::Vo(parent.node, parent.types),
                    (None, Some(e)) => ExistsAnchor::Ehr(e.to_owned()),
                    (None, None) => {
                        return Err(SqlError::Unsupported(
                            "NOT CONTAINS without a containing object".to_owned(),
                        )
                        .into());
                    }
                };
                // the exclusion is the negation of "parent contains
                // <tree>" — the same disjunction-capable `EXISTS` builder,
                // negated. This generalises NOT CONTAINS to compound (AND/OR)
                // and further-nested operands (QUERY master03 §Containment,
                // §NOT).
                let inner = self.contained_exists(&anchor, &c.tree)?;
                self.q.and_where(inner.not());
                Ok(())
            }
        }
    }

    fn emit_rm(
        &mut self,
        sid: usize,
        r: &RmSource,
        ehr: Option<&str>,
        vo: Option<&VoGroup>,
    ) -> Result<VoGroup, AqlError> {
        let node = format!("n{sid}");
        // The edge kind is classified from the RM relationship of BOTH
        // operands' types: the child alone does not determine the join shape.
        let edge = match vo {
            Some(parent) => Some(classify_edge(&parent.types, &r.rm_type)?),
            None => None,
        };
        let structural = match (edge, vo) {
            (Some(EdgeKind::Structural), Some(parent)) => Some(parent),
            _ => None,
        };
        // A node read inside its object is already hot and inside its parent's
        // interval, and with the source's conditions keeps only the rows they admit.
        let mut fenced = false;
        let mut kept_inside = false;
        match structural {
            Some(parent) if self.ctx.names_ehrs() => {
                self.q.from_function(
                    contained_rows(&node, &parent.node, Vec::new()),
                    iden(node.as_str()),
                );
                fenced = true;
            }
            // NOTE: our own design (#6243, #6263), with an anchor the anchor is the entry and a
            // contained node is read inside its object.
            Some(parent) if !self.streaming && self.takes_anchor() => {
                let inner = format!("{node}_s");
                let conds = self.rm_conds(&inner, r)?;
                self.q.from_function(
                    contained_rows(&node, &parent.node, conds),
                    iden(node.as_str()),
                );
                fenced = true;
                kept_inside = true;
            }
            _ => {
                self.q.from_as(Node::Table, iden(node.as_str()));
            }
        }
        if !fenced {
            self.q.and_where(hot(&node, Node::Tier));
        }
        self.node_alias.insert(sid, node.clone());
        if let Some(parent) = structural {
            if !kept_inside {
                for cond in self.rm_conds(&node, r)? {
                    self.q.and_where(cond);
                }
            }
            if !fenced {
                self.q
                    .and_where(descendant_in_from(&node, &parent.node, &parent.types));
            }
            Ok(VoGroup {
                node,
                vo: parent.vo.clone(),
                types: r.rm_type.clone(),
            })
        } else {
            let voa = format!("v{sid}");
            self.q.from_as(VersionRow::Table, iden(voa.as_str()));
            self.q.and_where(hot(&voa, VersionRow::Tier));
            self.q
                .and_where(col(&node, Node::VoId).eq(col(&voa, VersionRow::VoId)));
            self.q
                .and_where(col(&node, Node::SysVersion).eq(node_key(&voa, &r.scope)));
            // A class that occurs only as its object's root is the `num = 0`
            // row, so the node probe is one primary-key row, not a scan of the
            // whole version's nodes filtered by type (#4089). A party is read
            // so when the statement names its objects (`Self::names_roots`).
            self.vo_alias.insert(sid, voa.clone());
            let named = !is_root_only(&r.rm_type) && self.names_roots(sid, &r.rm_type)?;
            if named || is_root_only(&r.rm_type) {
                self.q.and_where(col(&node, Node::Num).eq(0));
                // NOTE: our own design (#5782), a uid-ordered walk skips other classes first.
                let kinds = r.rm_type.names().iter().cloned();
                self.q.and_where(col(&voa, VersionRow::Kind).is_in(kinds));
            }
            // The audit join is summoned lazily (`ensure_audit`) by the
            // version-field expressions that actually read it — a query that
            // never projects/filters audit fields pays no join to the
            // ever-growing audit table.
            self.push_scope(&voa, &r.scope)?;
            self.group_roots.push(node.clone());
            self.group_vos.push(voa.clone());
            // NOTE: our own design (#8418), the root's type is its version's `kind`; stated twice,
            // the planner counts it twice and enters by the type of every root in the store.
            let conds = if named {
                self.source_conds(&node, r)?
            } else {
                self.rm_conds(&node, r)?
            };
            for cond in conds {
                self.q.and_where(cond);
            }
            if let Some(e) = ehr {
                // The EHR link binds on the version SPINE only: one owning EHR
                // per versioned object (RM ehr master04 §EHR) makes the node
                // rows' `ehr_id` equal by construction, and the spine predicate
                // drives idx_version_hot_ehr with no per-node-row index.
                self.q
                    .and_where(col(&voa, VersionRow::EhrId).eq(col(e, Ehr::Id)));
                self.roots_linked_to_ehr.insert(node.clone(), e.to_owned());
            }
            // FolderItems: the child's own version group is open; the
            // reference edge itself is the correlated `items` lookup over the
            // parent folder's subtree (RM common master05 — folders hold
            // references to versioned objects).
            if let (Some(EdgeKind::FolderItems), Some(parent)) = (edge, vo) {
                self.q.and_where(folder_items_exists(&parent.node, &node));
            }
            // The child's version group serves both edges of the union: a
            // by-value child's spine row IS the parent's.
            if let (Some(EdgeKind::FolderChild), Some(parent)) = (edge, vo) {
                self.q.and_where(folder_child(&node, &parent.node));
            }
            Ok(VoGroup {
                node,
                vo: voa,
                types: r.rm_type.clone(),
            })
        }
    }

    /// Build the correlated `EXISTS` boolean for "the `anchor` object contains
    /// `tree`" (QUERY master03 §Containment). Recurses through `AND`/`OR`
    /// subtrees (each a conjunction / disjunction of `EXISTS`) and nested
    /// `[NOT] CONTAINS` within an operand. Used by both OR-containment and
    /// the generalised NOT-CONTAINS anti-join.
    pub(super) fn contained_exists(
        &mut self,
        anchor: &ExistsAnchor,
        tree: &ContainsTree,
    ) -> Result<Expr, AqlError> {
        match tree {
            ContainsTree::And(a, b) => Ok(self
                .contained_exists(anchor, a)?
                .and(self.contained_exists(anchor, b)?)),
            ContainsTree::Or(a, b) => Ok(self
                .contained_exists(anchor, a)?
                .or(self.contained_exists(anchor, b)?)),
            ContainsTree::Operand { source, contained } => {
                let contained = contained.as_deref();
                let r = match self.ir.sources.get(source.0) {
                    Some(Source::Rm(r)) => r.clone(),
                    Some(Source::Version(_)) => {
                        return self.version_exists(anchor, source.0, contained);
                    }
                    Some(Source::Ehr(_)) | None => return Err(not_contained()),
                };
                let alias = format!("x{}", self.next_ctr());
                let mut sub = Query::select();
                sub.expr(Expr::val(1));
                sub.from_as(Node::Table, iden(alias.as_str()));
                sub.and_where(hot(&alias, Node::Tier));
                self.anchor_correlation(&mut sub, anchor, &alias, &r.rm_type, &r.scope)?;
                for cond in self.rm_conds(&alias, &r)? {
                    sub.and_where(cond);
                }
                let below = ExistsAnchor::Vo(alias.clone(), r.rm_type.clone());
                if let Some(cond) = self.nested_condition(&below, contained)? {
                    sub.and_where(cond);
                }
                Ok(Expr::exists(sub))
            }
        }
    }

    /// Correlate an `EXISTS` subquery's operand node (`alias`) to its anchor:
    /// the classified containment edge for a VO anchor (structural interval,
    /// strict folder-subtree interval, or the `FOLDER.items` reference
    /// resolution), or an `ehr_id` join plus version scope for a VO contained in
    /// an EHR.
    pub(super) fn anchor_correlation(
        &mut self,
        sub: &mut SelectStatement,
        anchor: &ExistsAnchor,
        alias: &str,
        child_types: &crate::aql::ir::TypeSet,
        scope: &VersionScope,
    ) -> Result<(), AqlError> {
        match anchor {
            ExistsAnchor::Vo(parent, parent_types) => {
                match classify_edge(parent_types, child_types)? {
                    EdgeKind::Structural => {
                        sub.and_where(strict_descendant(alias, parent));
                    }
                    EdgeKind::FolderChild => {
                        // NOTE: QUERY master03 §Version predicate, it selects versions of the FOLDER it
                        // stands on, and one referred to is another object, read at its latest.
                        if matches!(scope, VersionScope::Predicate(_)) {
                            return Err(SqlError::Unsupported(
                                "a FOLDER below the FOLDER of a VERSION with a predicate, \
                                 under OR or NOT CONTAINS"
                                    .to_owned(),
                            )
                            .into());
                        }
                        // The union edge: an items-referenced VERSIONED_FOLDER
                        // needs the child's own version spine + scope, which a
                        // by-value descendant satisfies too by sharing the
                        // parent's spine row.
                        let voa = self.branch_spine(sub, alias, child_types, scope);
                        self.bind_branch_scope(sub, &voa, scope)?;
                        sub.and_where(folder_child(alias, parent));
                    }
                    EdgeKind::FolderItems => {
                        // The child is its own versioned object: bind its
                        // version spine + scope (the Ehr arm's shape), then
                        // the reference edge over the anchor folder's subtree.
                        let voa = self.branch_spine(sub, alias, child_types, scope);
                        self.bind_branch_scope(sub, &voa, scope)?;
                        sub.and_where(folder_items_exists(parent, alias));
                    }
                }
                Ok(())
            }
            ExistsAnchor::Version(v, key, types) => {
                if classify_edge(types, child_types)? != EdgeKind::Structural {
                    return Err(SqlError::Unsupported(
                        "a reference edge below a root without its node row".to_owned(),
                    )
                    .into());
                }
                sub.and_where(col(alias, Node::VoId).eq(col(v, VersionRow::VoId)))
                    .and_where(col(alias, Node::SysVersion).eq(key.clone()))
                    .and_where(col(alias, Node::Num).gt(0));
                Ok(())
            }
            ExistsAnchor::Content(held) => {
                self.hold_branch_version(alias, child_types, held.version());
                for cond in held.holds(alias, child_types)? {
                    sub.and_where(cond);
                }
                Ok(())
            }
            ExistsAnchor::Ehr(e) => {
                let voa = self.branch_spine(sub, alias, child_types, scope);
                sub.and_where(col(alias, Node::EhrId).eq(col(e, Ehr::Id)));
                // Same version-spine mirror as the FROM path (see above):
                // lets the planner bound the EXISTS by the EHR instead of the
                // corpus. Identical semantics by construction.
                sub.and_where(col(&voa, VersionRow::EhrId).eq(col(e, Ehr::Id)));
                self.bind_branch_scope(sub, &voa, scope)
            }
        }
    }

    /// Joins the operand node's own version row into an `EXISTS` subquery: a
    /// hot-tier row of the node's versioned object whose node key under
    /// `scope` is the node's `sys_version` (`head::node_key`, the head's under
    /// `LATEST_VERSION`, #4944), and returns that row's alias.
    fn branch_spine(
        &mut self,
        sub: &mut SelectStatement,
        alias: &str,
        types: &crate::aql::ir::TypeSet,
        scope: &VersionScope,
    ) -> String {
        let voa = format!("xv{}", self.next_ctr());
        self.hold_branch_version(alias, types, &voa);
        sub.from_as(VersionRow::Table, iden(voa.as_str()));
        sub.and_where(hot(&voa, VersionRow::Tier));
        sub.and_where(col(alias, Node::VoId).eq(col(&voa, VersionRow::VoId)));
        sub.and_where(col(alias, Node::SysVersion).eq(node_key(&voa, scope)));
        voa
    }

    /// Binds the version scope of an `OR`/`NOT CONTAINS` branch's own version
    /// row `voa` through [`bind_head`]: the latest version under `LATEST_VERSION`,
    /// every version under `ALL_VERSIONS`, those it holds for under a predicate.
    ///
    /// # Errors
    /// [`AqlError`] for a predicate whose field or value does not compare.
    pub(super) fn bind_branch_scope(
        &mut self,
        sub: &mut SelectStatement,
        voa: &str,
        scope: &VersionScope,
    ) -> Result<(), AqlError> {
        let latest = matches!(scope, VersionScope::Latest);
        bind_head(sub, voa, latest, self.gates, HeadPlacement::From);
        if let VersionScope::Predicate(p) = scope {
            sub.and_where(self.version_cond(voa, p)?);
        }
        Ok(())
    }

    /// Join the EHR's current `EHR_STATUS` versioned-object root node for an EHR
    /// source, once, and register it as that source's node so the whole-object /
    /// anchor-walk / fragment machinery resolves paths under `ehr_status`.
    ///
    /// `EHR` is not a `node` and `EHR_STATUS` is a *separate* VO (RM 1.2.0
    /// `EHR.ehr_status`), so this is an engine-level join on the store, not a
    /// node-tree walk: `version.ehr_id = ehr.id`, `kind = 'EHR_STATUS'`, the
    /// object's latest version, root node (`num = 0`). Every
    /// EHR has exactly one current `EHR_STATUS`, so the inner join is 1:1. The
    /// population/`ehr_id` gates already constrain the `ehr` row, so the joined
    /// status inherits that scope transitively (no separate gating).
    pub(super) fn ensure_ehr_status_root(&mut self, ehr_sid: usize) -> Result<String, AqlError> {
        if let Some(a) = self.ehr_status_node.get(&ehr_sid) {
            return Ok(a.clone());
        }
        let ehr = self.ehr_alias.get(&ehr_sid).cloned().ok_or_else(|| {
            SqlError::Unsupported("ehr_status path on a non-EHR source".to_owned())
        })?;
        let vo = format!("esv{}", self.next_ctr());
        let node = format!("esn{}", self.next_ctr());
        let vo_link = col(&vo, VersionRow::EhrId).eq(col(&ehr, Ehr::Id));
        let node_link = col(&node, Node::VoId)
            .eq(col(&vo, VersionRow::VoId))
            .and(col(&node, Node::SysVersion).eq(node_key(&vo, &VersionScope::Latest)));
        // Current = the latest version (RM common latest_version), the head
        // bound before the node row that joins its content key.
        if self.streaming {
            self.q.join_as(
                JoinType::Join,
                VersionRow::Table,
                iden(vo.as_str()),
                vo_link,
            );
            bind_head(&mut self.q, &vo, true, self.gates, HeadPlacement::Join);
            self.q
                .join_as(JoinType::Join, Node::Table, iden(node.as_str()), node_link);
        } else {
            self.q.from_as(VersionRow::Table, iden(vo.as_str()));
            bind_head(&mut self.q, &vo, true, self.gates, HeadPlacement::From);
            self.q.from_as(Node::Table, iden(node.as_str()));
            self.q.and_where(vo_link);
            self.q.and_where(node_link);
        }
        self.q.and_where(hot(&vo, VersionRow::Tier));
        self.q.and_where(hot(&node, Node::Tier));
        self.q
            .and_where(col(&vo, VersionRow::Kind).eq(Expr::val("EHR_STATUS")));
        self.q.and_where(col(&node, Node::Num).eq(Expr::val(0)));
        self.ehr_status_node.insert(ehr_sid, node.clone());
        self.ehr_status_vo.insert(ehr_sid, vo);
        // Register as the source node so `source_node`/`whole_object_alias`/
        // `data_leaf_expr` (which start from the leaf's source node) resolve the
        // EHR_STATUS root; the EHR source has no other node entry.
        self.node_alias.insert(ehr_sid, node.clone());
        Ok(node)
    }

    pub(super) fn ensure_audit(&mut self, voa: &str) -> String {
        if let Some(a) = self.audit_alias.get(voa) {
            return a.clone();
        }
        let alias = format!("a_{voa}");
        let cond = col(&alias, CommitAudit::Id).eq(col(voa, VersionRow::CommitAuditId));
        if self.streaming {
            self.q.join_as(
                JoinType::Join,
                CommitAudit::Table,
                iden(alias.as_str()),
                cond,
            );
        } else {
            self.q.from_as(CommitAudit::Table, iden(alias.as_str()));
            self.q.and_where(cond);
        }
        self.audit_alias.insert(voa.to_owned(), alias.clone());
        alias
    }

    /// The conditions of the class predicate of the `EHR` source `source`, all of
    /// which must hold: one for each predicate, made as the same comparison in
    /// `WHERE` ([`Self::compare_expr`]), and one for each `OR` group.
    ///
    /// # Errors
    /// The refusals of that comparison.
    pub(super) fn ehr_conds(
        &mut self,
        source: SourceId,
        constraint: &EhrConstraint,
    ) -> Result<Vec<Expr>, AqlError> {
        let path = |field| Operand::Path(PathTarget::Ehr { source, field });
        let mut conds = Vec::with_capacity(constraint.predicates.len());
        for p in &constraint.predicates {
            let value = match &p.value {
                Compared::Value(Bind::Literal(literal)) => Operand::Literal(literal.clone()),
                Compared::Value(Bind::Param(name)) => Operand::Param(name.clone()),
                Compared::Path(other) => path(*other),
            };
            conds.push(self.compare_expr(&path(p.field), p.op, &value, p.field.coercion())?);
        }
        for members in &constraint.any_of {
            let members: Vec<Vec<Expr>> = members
                .iter()
                .map(|member| self.ehr_conds(source, member))
                .collect::<Result<_, _>>()?;
            conds.push(any_of(members));
        }
        Ok(conds)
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

/// The refusal of an `EHR` inside another object: no object of the record holds
/// one (RM ehr master04 §The Parts of the EHR).
fn not_contained() -> AqlError {
    SqlError::Unsupported("an EHR under OR or NOT CONTAINS".to_owned()).into()
}

/// The VO-root RM types the store versions independently (RM common master06
/// versioned objects), decided from the storage domain itself
/// ([`crate::versioning::Kind`], the `version.kind` discriminants) rather
/// than a restated list — a kind added there is a VO root here.
pub(super) fn is_vo_root_type(t: &str) -> bool {
    crate::versioning::Kind::from_type(t).is_some()
}

/// The `LATERAL` FROM item of a left binding over `table` on a comma-separated
/// FROM list: a subquery over a one-row left join, so the binding yields one
/// row per row `on` admits and one all-`NULL` row when it admits none.
/// `inner` is the alias `on` is written over; `node` rows come in document
/// order.
///
/// The planner estimates a subquery's rows from its own plan, about one per
/// probe of a node's children, where a set-returning function over an array is
/// estimated at ten rows, which multiplied a chain of bindings tenfold per step
/// (#4430, #4431). sea-query builds a `LATERAL` subquery only as a join, so the
/// item is written as a call of `LATERAL` on the parenthesized subquery, which
/// PostgreSQL reads as `LATERAL select_with_parens`.
pub(super) fn binding_rows(
    table: &BoundTable,
    alias: &str,
    inner: &str,
    on: Expr,
) -> sea_query::FunctionCall {
    let mut one = Query::select();
    one.expr(Expr::val(1));
    let mut rows = Query::select();
    rows.column((iden(inner), Asterisk))
        .from_subquery(one, iden(&format!("{alias}_one")));
    match table {
        // NOTE: our own design (#7553), only the streaming shape binds a subtree's array, so the
        // flat shape's binding reads the node rows themselves.
        BoundTable::Node | BoundTable::Subtree(_) => rows
            .join_as(JoinType::LeftJoin, Node::Table, iden(inner), on)
            .order_by_expr(col(inner, Node::Num), sea_query::Order::Asc),
        BoundTable::Version => rows.join_as(JoinType::LeftJoin, VersionRow::Table, iden(inner), on),
        BoundTable::Audit => rows.join_as(JoinType::LeftJoin, CommitAudit::Table, iden(inner), on),
    };
    rows.offset(0);
    sea_query::Func::cust(iden("LATERAL")).arg(Expr::from(rows))
}
