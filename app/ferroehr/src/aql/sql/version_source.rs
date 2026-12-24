// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lowering of a `VERSION` operand of the FROM clause (QUERY master03
//! §Containment).
//!
//! It is the version group of the object it contains, or the version rows of
//! every object when it contains nothing (#8126).

use sea_query::ExprTrait as _;

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{Contained, Link, Source, TypeSet};
use crate::db::iden::{Ehr, VersionRow};

use super::expr::{col, hot, iden};
use super::{Builder, VoGroup};

impl Builder<'_> {
    /// Lowers a VERSION operand: it adopts the version group of the object it
    /// contains, and with nothing below it opens the version rows themselves
    /// ([`Self::bind_versions`]).
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for `VERSION NOT CONTAINS` and for a VERSION
    /// that contains nothing inside a versioned object, plus the child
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
            Some(_) => {
                return Err(SqlError::Unsupported("VERSION NOT CONTAINS".to_owned()).into());
            }
            None if vo.is_some() => {
                return Err(SqlError::Unsupported(
                    "a VERSION with no class below it inside a versioned object".to_owned(),
                )
                .into());
            }
            None => Some(self.bind_versions(sid, ehr)?),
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
}
