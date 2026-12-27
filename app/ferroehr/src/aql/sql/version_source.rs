// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lowering of a `VERSION` operand of the FROM clause (QUERY master03
//! §Containment).
//!
//! It is the version group of the object it contains, or the version rows of
//! every object when it contains nothing (#8126). Under `OR` and `NOT CONTAINS`
//! it is an `EXISTS` of a version row in its scope that holds what it contains
//! (#8499): one version row for the whole subtree, read through its head row, so
//! a restricted object and one the caller may not read are no versions there
//! either.

use std::collections::BTreeSet;

use sea_query::{Expr, ExprTrait as _, Query};

use crate::aql::compared::Compared;
use crate::aql::error::{AqlError, AqlFeatureError, SqlError};
use crate::aql::ir::{
    Contained, ContainsTree, Link, RmSource, Source, TypeSet, VersionMetaPredicate, VersionScope,
};
use crate::db::iden::{CommitAudit, Ehr, Node, VersionRow};

use super::expr::{col, hot, iden};
use super::field::reads_audit;
use super::from::{
    BoundTable, BranchParent, EdgeKind, ExistsAnchor, classify_edge, folder_child,
    folder_items_exists,
};
use super::head::is_root_only;
use super::{Builder, VoGroup};

/// A VERSION operand: its source id and what it contains.
type Operand<'t> = (usize, Option<&'t Contained>);

/// The content of one version row: its node rows, the root included.
#[derive(Debug, Clone)]
pub(super) struct VersionContent {
    /// The alias of the version row.
    version: String,
    /// The `FOLDER` node, with its types, whose references reach the version.
    folder: Option<(String, TypeSet)>,
}

impl VersionContent {
    /// The conditions that make the node row `node`, of the types `types`, one
    /// this version holds.
    ///
    /// # Errors
    /// [`AqlFeatureError::UnsupportedContainment`] for a class no reference of a
    /// `FOLDER` names.
    pub(super) fn holds(&self, node: &str, types: &TypeSet) -> Result<Vec<Expr>, AqlError> {
        let version = self.version.as_str();
        // NOTE: `head::node_key`, our own design, the content key is right under every scope.
        let mut conds = vec![
            col(node, Node::VoId).eq(col(version, VersionRow::VoId)),
            col(node, Node::SysVersion).eq(col(version, VersionRow::ContentKey)),
        ];
        if is_root_only(types) {
            conds.push(col(node, Node::Num).eq(0));
        }
        if let Some((folder, held_by)) = &self.folder {
            conds.push(match classify_edge(held_by, types)? {
                EdgeKind::FolderItems => folder_items_exists(folder, node),
                EdgeKind::FolderChild => folder_child(node, folder),
                EdgeKind::Structural => {
                    return Err(no_containment(
                        &held_by.names().join("|"),
                        &format!("VERSION CONTAINS {}", types.names().join("|")),
                    ));
                }
            });
        }
        Ok(conds)
    }
}

/// The refusal of a pair the RM gives no containment.
fn no_containment(parent: &str, child: &str) -> AqlError {
    AqlFeatureError::UnsupportedContainment(parent.to_owned(), child.to_owned()).into()
}

/// The `FOLDER` whose references reach a VERSION inside `anchor`; `None` under
/// an EHR.
///
/// An EHR holds versioned objects and a `FOLDER` refers to them (RM ehr master04
/// §The Parts of the EHR, RM common master05); the content of a version holds
/// neither an object nor a version of one. What a `FOLDER` refers to is known by
/// the class below the VERSION, so one that states none has no reference to
/// follow.
///
/// # Errors
/// [`AqlFeatureError::UnsupportedContainment`] for any other anchor.
fn referring_folder(
    anchor: &ExistsAnchor,
    contained: Option<&Contained>,
) -> Result<Option<(String, TypeSet)>, AqlError> {
    let parent = match anchor {
        ExistsAnchor::Ehr(_) => return Ok(None),
        ExistsAnchor::Vo(node, types) => {
            let folder = types.is_singleton() && types.contains("FOLDER");
            if folder && contained.is_some_and(|c| c.link == Link::Contains) {
                return Ok(Some((node.clone(), types.clone())));
            }
            types.names().join("|")
        }
        ExistsAnchor::Version(_, _, types) => types.names().join("|"),
        ExistsAnchor::Content(_) => "VERSION".to_owned(),
    };
    Err(no_containment(&parent, "VERSION"))
}

impl Builder<'_> {
    /// Lowers a VERSION operand: it adopts the version group of the object it
    /// contains, and with nothing below it opens the version rows themselves
    /// ([`Self::bind_versions`]).
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for a VERSION that contains nothing, or states
    /// what it does not contain, inside a versioned object, plus the child
    /// lowering.
    pub(super) fn walk_version_source(
        &mut self,
        sid: usize,
        contained: Option<&Contained>,
        ehr: Option<&str>,
        vo: Option<VoGroup>,
    ) -> Result<Option<VoGroup>, AqlError> {
        let child = match contained {
            Some(Contained {
                link: Link::Contains,
                tree,
            }) => self.walk(tree, ehr, vo)?,
            _ if vo.is_some() => {
                return Err(SqlError::Unsupported(
                    "a VERSION with no class below it inside a versioned object".to_owned(),
                )
                .into());
            }
            _ => {
                let group = self.bind_versions(sid, ehr)?;
                if let Some(cond) = self.content_cond(&group.vo, None, contained)? {
                    self.q.and_where(cond);
                }
                Some(group)
            }
        };
        if let Some(g) = &child {
            self.version_vo.insert(sid, g.vo.clone());
        }
        Ok(child)
    }

    /// Opens the version rows of a VERSION that names no class below it.
    ///
    /// They are one row for each version its scope selects, of every class of
    /// versioned object, a version that logically deletes its object included
    /// (RM common master06 §Logical Deletion). The version row is the group's root, since
    /// a deleted version has no node row to bind.
    ///
    /// The head row every other version group binds decides these too, so the
    /// restriction and the access gates hold for them unchanged. No openEHR
    /// spec governs the join mechanics: our own design.
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] when `sid` names no VERSION, or from the
    /// scope's predicate.
    fn bind_versions(&mut self, sid: usize, ehr: Option<&str>) -> Result<VoGroup, AqlError> {
        let Some(Source::Version(source)) = self.ir.sources.get(sid).cloned() else {
            return Err(SqlError::Unsupported("an operand that is no VERSION".to_owned()).into());
        };
        let voa = format!("v{sid}");
        self.q.from_as(VersionRow::Table, iden(voa.as_str()));
        self.q.and_where(hot(&voa, VersionRow::Tier));
        self.push_scope(&voa, &source.scope)?;
        self.group_roots.push(voa.clone());
        self.group_vos.push(voa.clone());
        if let Some(e) = ehr {
            self.q
                .and_where(col(&voa, VersionRow::EhrId).eq(col(e, Ehr::Id)));
            self.roots_linked_to_ehr.insert(voa.clone(), e.to_owned());
        }
        Ok(VoGroup {
            node: voa.clone(),
            vo: voa,
            types: TypeSet::default(),
        })
    }

    /// The scope of the VERSION `sid`, and the VERSION directly below it, with
    /// what that one contains, whose version it adopts.
    ///
    /// A `VERSIONED_OBJECT` contains the `VERSION` that sets the scope, as in
    /// [`Self::walk_version_source`].
    ///
    /// # Errors
    /// [`AqlFeatureError::UnsupportedContainment`] for a VERSION with a predicate
    /// that contains a VERSION of another scope, whose predicate would not count.
    fn version_scope<'t>(
        &self,
        sid: usize,
        contained: Option<&'t Contained>,
    ) -> Result<(VersionScope, Option<Operand<'t>>), AqlError> {
        let Some(Source::Version(outer)) = self.ir.sources.get(sid) else {
            return Err(SqlError::Unsupported("an operand that is no VERSION".to_owned()).into());
        };
        let below = match contained {
            Some(Contained {
                link: Link::Contains,
                tree: ContainsTree::Operand { source, contained },
            }) => match self.ir.sources.get(source.0) {
                Some(Source::Version(inner)) => {
                    if matches!(outer.scope, VersionScope::Predicate(_))
                        && outer.scope != inner.scope
                    {
                        return Err(no_containment("VERSION", "VERSION"));
                    }
                    Some((source.0, contained.as_deref()))
                }
                _ => None,
            },
            _ => None,
        };
        Ok((outer.scope.clone(), below))
    }

    /// The condition the `[NOT] CONTAINS` of a VERSION puts on its version row
    /// `version`, if it carries one.
    ///
    /// # Errors
    /// The containment lowerings of [`Self::contained_exists`].
    fn content_cond(
        &mut self,
        version: &str,
        folder: Option<(String, TypeSet)>,
        contained: Option<&Contained>,
    ) -> Result<Option<Expr>, AqlError> {
        let held = VersionContent {
            version: version.to_owned(),
            folder,
        };
        self.nested_condition(&ExistsAnchor::Content(held), contained)
    }

    /// The `EXISTS` of "`anchor` contains the VERSION `sid`" (QUERY master03
    /// §Containment): a version row its scope selects that holds what it
    /// contains.
    ///
    /// # Errors
    /// [`AqlFeatureError::UnsupportedContainment`] for an anchor that contains no
    /// version, plus the scope and containment lowerings.
    pub(super) fn version_exists(
        &mut self,
        anchor: &ExistsAnchor,
        sid: usize,
        contained: Option<&Contained>,
    ) -> Result<Expr, AqlError> {
        let (scope, below) = self.version_scope(sid, contained)?;
        if let Some((inner, contained)) = below {
            return self.version_exists(anchor, inner, contained);
        }
        let folder = referring_folder(anchor, contained)?;
        let voa = format!("xv{}", self.next_ctr());
        let mut sub = Query::select();
        sub.expr(Expr::val(1))
            .from_as(VersionRow::Table, iden(voa.as_str()))
            .and_where(hot(&voa, VersionRow::Tier));
        if let ExistsAnchor::Ehr(e) = anchor {
            sub.and_where(col(&voa, VersionRow::EhrId).eq(col(e, Ehr::Id)));
        }
        self.bind_branch_scope(&mut sub, &voa, &scope)?;
        if let Some(cond) = self.content_cond(&voa, folder, contained)? {
            sub.and_where(cond);
        }
        Ok(Expr::exists(sub))
    }

    /// Left-binds the VERSION `sid` of an `OR` branch, then what it contains, and
    /// returns the alias of its version row, whose columns are `NULL` in a row
    /// its branch did not match.
    ///
    /// The binding admits exactly the version rows [`Self::version_exists`]
    /// finds. Outside an EHR it carries the root gates of
    /// [`Self::apply_ehr_scope`] and [`Self::apply_population_gate`] itself.
    ///
    /// # Errors
    /// As [`Self::version_exists`].
    pub(super) fn bind_version_branch(
        &mut self,
        parent: &BranchParent,
        sid: usize,
        contained: Option<&Contained>,
        siblings: &[Expr],
        referenced: &BTreeSet<usize>,
        ehr: Option<&str>,
    ) -> Result<String, AqlError> {
        let (scope, below) = self.version_scope(sid, contained)?;
        if let Some((inner, contained)) = below {
            let version =
                self.bind_version_branch(parent, inner, contained, siblings, referenced, ehr)?;
            self.version_vo.insert(sid, version.clone());
            return Ok(version);
        }
        let folder = referring_folder(&parent.exists_anchor(), contained)?;
        let version = self.left_bind_rows(BoundTable::Version, |b, inner| {
            let mut on = vec![hot(inner, VersionRow::Tier)];
            if let Some(e) = ehr {
                on.push(col(inner, VersionRow::EhrId).eq(col(e, Ehr::Id)));
            }
            let mut head = Query::select();
            head.expr(Expr::val(1));
            b.bind_branch_scope(&mut head, inner, &scope)?;
            on.push(Expr::exists(head));
            on.extend(b.content_cond(inner, folder.clone(), contained)?);
            on.extend_from_slice(siblings);
            if ehr.is_none() {
                on.extend(b.root_scope_conds(&col(inner, VersionRow::EhrId)));
                on.extend(b.population_cond(inner));
            }
            Ok(on)
        })?;
        self.version_vo.insert(sid, version.clone());
        self.branch_roots.push((version.clone(), version.clone()));
        if let Some(Contained {
            link: Link::Contains,
            tree,
        }) = contained
        {
            let held = BranchParent::Content(VersionContent {
                version: version.clone(),
                folder,
            });
            self.bind_branch(&held, tree, &[], referenced, ehr)?;
        }
        Ok(version)
    }

    /// Left-binds the nodes of the source `sid` that the bound version `held`
    /// contains, and returns the group its nested containment binds under.
    ///
    /// # Errors
    /// The condition lowerings.
    pub(super) fn bind_content(
        &mut self,
        held: &VersionContent,
        sid: usize,
        r: &RmSource,
        siblings: &[Expr],
        contained: Option<&Contained>,
    ) -> Result<VoGroup, AqlError> {
        let node = self.left_bind_rows(BoundTable::Node, |b, inner| {
            let mut on = vec![hot(inner, Node::Tier)];
            on.extend(held.holds(inner, &r.rm_type)?);
            on.extend(b.rm_conds(inner, r)?);
            on.extend_from_slice(siblings);
            let below = ExistsAnchor::Vo(inner.to_owned(), r.rm_type.clone());
            on.extend(b.nested_condition(&below, contained)?);
            Ok(on)
        })?;
        self.node_alias.insert(sid, node.clone());
        self.vo_alias.insert(sid, held.version.clone());
        Ok(VoGroup {
            node,
            vo: held.version.clone(),
            types: r.rm_type.clone(),
        })
    }

    /// The version predicate `p` on the row `voa` of a subquery or a left
    /// binding, as one condition: the commit audit it reads is an `EXISTS` of
    /// its own, since the statement's FROM list cannot name `voa`.
    ///
    /// # Errors
    /// [`AqlError`] for a field or a value that does not compare.
    pub(super) fn version_cond(
        &mut self,
        voa: &str,
        p: &VersionMetaPredicate,
    ) -> Result<Expr, AqlError> {
        let audit = format!("a_{voa}");
        self.audit_alias.insert(voa.to_owned(), audit.clone());
        let test = self.version_test(voa, p)?;
        self.audit_alias.remove(voa);
        let other = match &p.value {
            Compared::Path(field) => reads_audit(*field),
            Compared::Value(_) => false,
        };
        if !other && !reads_audit(p.field) {
            return Ok(test);
        }
        let mut sub = Query::select();
        sub.expr(Expr::val(1))
            .from_as(CommitAudit::Table, iden(audit.as_str()))
            .and_where(col(&audit, CommitAudit::Id).eq(col(voa, VersionRow::CommitAuditId)))
            .and_where(test);
        Ok(Expr::exists(sub))
    }
}
