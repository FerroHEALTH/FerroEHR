// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records and objects a condition names by their ids, stated on the
//! column their key index holds.
//!
//! An id is compared as text, and no index holds the text of an EHR id, nor
//! serves a pattern on the text of a version uid outside the `C` collation
//! (PostgreSQL 18, "Operator Classes and Operator Families"). The planner then
//! reads every row, and guesses how many it keeps, so each join after it reads
//! the store too. The same condition on the `uuid` column reads the named rows
//! and is counted from the ids. No openEHR spec governs access paths: our own
//! design.

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait as _, Value};
use uuid::Uuid;

use super::Builder;
use super::expr::{cast, col};
use crate::aql::error::AqlError;
use crate::aql::ir::{self, Bind, EhrField, Operand, PathTarget, TypeSet, VersionField};
use crate::db::iden::{Ehr, VersionRow};
use crate::versioning::Kind;

/// The characters of an id's canonical text.
const ID_TEXT: usize = uuid::fmt::Hyphenated::LENGTH;

impl Builder<'_> {
    /// `e/ehr_id/value matches {…}` as a comparison of `ehr.id` with the ids of
    /// the list, or `None` for any other path and for a list that holds a value
    /// that is no string.
    ///
    /// Each member names the EHR that `=` finds by it
    /// ([`super::Builder::compare_expr`]), whatever the case of its letters
    /// (BASE `base_types` master05 §Composite Identifiers and Case). A member
    /// that is no id equals no EHR and is left out.
    ///
    /// # Errors
    /// [`crate::aql::error::SqlError::UnboundParameter`] for an unbound
    /// parameter.
    pub(super) fn given_ehrs(
        &self,
        path: &PathTarget,
        values: &[Bind],
    ) -> Result<Option<Expr>, AqlError> {
        let PathTarget::Ehr {
            source,
            field: EhrField::EhrId | EhrField::Whole,
        } = path
        else {
            return Ok(None);
        };
        let Some(alias) = self.ehr_alias.get(&source.0) else {
            return Ok(None);
        };
        let mut ids = Vec::with_capacity(values.len());
        for value in values {
            let Value::String(Some(text)) = self.bind_value(value)? else {
                return Ok(None);
            };
            // NOTE: a text that is no id is a legal operand that names nothing (BASE
            // `OBJECT_ID.value` is a String), so the failed parse is the answer.
            ids.extend(text.parse::<Uuid>().ok().map(uuid_value));
        }
        Ok(Some(if ids.is_empty() {
            Expr::val(false)
        } else {
            col(alias, Ehr::Id).is_in(ids)
        }))
    }

    /// The versioned object that a version uid `path` `LIKE` the SQL pattern
    /// `pattern` names, as a condition on `version.vo_id`; `None` for any other
    /// path and for a pattern that does not open with a whole id.
    ///
    /// The uid opens with the text of `vo_id` ([`super::compact::version_uid_text`]),
    /// so the condition holds wherever the `LIKE` does and is unknown where it
    /// is: beside it, it changes no answer.
    pub(super) fn given_object(&mut self, path: &PathTarget, pattern: &str) -> Option<Expr> {
        let id = canonical(pattern.get(..ID_TEXT)?)?;
        let version = match path {
            PathTarget::Data(leaf) => {
                let (_, whole) = self.version_uid_text(leaf)?;
                if whole {
                    return None;
                }
                self.vo_alias.get(&leaf.source.0)?
            }
            PathTarget::Version {
                source,
                field: VersionField::Uid,
            } => self.version_vo.get(&source.0)?,
            PathTarget::Version { .. }
            | PathTarget::Ehr { .. }
            | PathTarget::EhrStatus(_)
            | PathTarget::Attestations { .. } => return None,
        };
        Some(col(version, VersionRow::VoId).eq(uuid_value(id)))
    }

    /// The versioned object of the one version of the alias `version` that `test`
    /// keeps, as a condition on `version.vo_id`: a conjunct compares its uid for
    /// equality with a text that opens with a whole id. `None` for any other
    /// test. Beside the comparison it changes no answer ([`Self::given_object`]).
    ///
    /// # Errors
    /// [`crate::aql::error::SqlError::UnboundParameter`] for an unbound
    /// parameter.
    pub(super) fn one_object(
        &mut self,
        version: &str,
        test: &ir::Expr,
    ) -> Result<Option<Expr>, AqlError> {
        let (path, uid) = match test {
            ir::Expr::And(a, b) => {
                return Ok(match self.one_object(version, a)? {
                    Some(object) => Some(object),
                    None => self.one_object(version, b)?,
                });
            }
            ir::Expr::Compare {
                lhs: Operand::Path(path),
                op: CompOp::Eq,
                rhs: uid,
                ..
            } if self.names_version(path, version) => (path, uid),
            ir::Expr::Compare { .. }
            | ir::Expr::Like { .. }
            | ir::Expr::Matches { .. }
            | ir::Expr::Exists(_)
            | ir::Expr::Const(_)
            | ir::Expr::Or(..)
            | ir::Expr::Not(_) => return Ok(None),
        };
        let uid = match uid {
            Operand::Param(name) => self.param_value(name)?,
            Operand::Literal(ir::TypedLit::String(uid)) => uid.clone().into(),
            Operand::Literal(_) | Operand::Path(_) | Operand::Function { .. } => return Ok(None),
        };
        Ok(match uid {
            Value::String(Some(uid)) => self.given_object(path, &uid),
            _ => None,
        })
    }

    /// Whether the statement binds the source `sid`, whose version alias stands,
    /// to the roots of objects it names by their ids: the source is of the
    /// demographic classes `types`, and the WHERE clause keeps no other object.
    ///
    /// A party holds another by a `PARTY_REF` (RM demographic, `ACTOR.roles`,
    /// `ROLE.performer`) and a relationship inside a party has no row of its own
    /// (`crate::storage::structure`), so each of these classes is a root. A
    /// statement that names no object keeps the condition on the type, by which
    /// it enters for the few objects of a rare class.
    ///
    /// # Errors
    /// [`crate::aql::error::SqlError::UnboundParameter`] for an unbound
    /// parameter.
    pub(super) fn names_roots(&mut self, sid: usize, types: &TypeSet) -> Result<bool, AqlError> {
        let ir = self.ir;
        let demographic = !types.is_empty()
            && types
                .names()
                .iter()
                .all(|t| Kind::from_type(t).is_some_and(Kind::is_demographic));
        match &ir.filter {
            Some(filter) if demographic => self.keeps_named(sid, filter),
            _ => Ok(false),
        }
    }

    /// Whether `test` keeps only objects of the source `sid` whose ids it holds.
    fn keeps_named(&mut self, sid: usize, test: &ir::Expr) -> Result<bool, AqlError> {
        let (path, uids) = match test {
            ir::Expr::And(a, b) => {
                return Ok(self.keeps_named(sid, a)? || self.keeps_named(sid, b)?);
            }
            ir::Expr::Or(a, b) => {
                return Ok(self.keeps_named(sid, a)? && self.keeps_named(sid, b)?);
            }
            ir::Expr::Like { path, pattern } => (path, vec![self.like_pattern(pattern)?.into()]),
            ir::Expr::Matches { path, values, .. } => {
                let uids: Result<Vec<Value>, AqlError> =
                    values.iter().map(|value| self.bind_value(value)).collect();
                (path, uids?)
            }
            ir::Expr::Compare {
                lhs: Operand::Path(path),
                op: CompOp::Eq,
                rhs: Operand::Param(name),
                ..
            } => (path, vec![self.param_value(name)?]),
            ir::Expr::Compare {
                lhs: Operand::Path(path),
                op: CompOp::Eq,
                rhs: Operand::Literal(ir::TypedLit::String(uid)),
                ..
            } => (path, vec![uid.clone().into()]),
            ir::Expr::Compare { .. }
            | ir::Expr::Exists(_)
            | ir::Expr::Const(_)
            | ir::Expr::Not(_) => return Ok(false),
        };
        let of_source = matches!(path, PathTarget::Data(leaf) if leaf.source.0 == sid);
        Ok(of_source
            && !uids.is_empty()
            && uids.iter().all(|uid| {
                matches!(uid, Value::String(Some(uid)) if self.given_object(path, uid).is_some())
            }))
    }
}

/// The id `text` is the canonical text of.
fn canonical(text: &str) -> Option<Uuid> {
    // NOTE: a text that is no id is a legal operand that names nothing (BASE `OBJECT_ID.value`
    // is a String), so the failed parse is the answer.
    let id = text.parse::<Uuid>().ok()?;
    (id.to_string() == text).then_some(id)
}

/// `id` bound as the equality of one EHR binds it (`predicate::ehr_id_compare`).
fn uuid_value(id: Uuid) -> Expr {
    cast(Expr::val(id.to_string()), "uuid")
}
