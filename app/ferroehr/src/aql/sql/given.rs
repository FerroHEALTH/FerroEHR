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

use sea_query::{Expr, ExprTrait as _, Value};
use uuid::Uuid;

use super::Builder;
use super::expr::{cast, col};
use crate::aql::error::AqlError;
use crate::aql::ir::{Bind, EhrField, PathTarget, VersionField};
use crate::db::iden::{Ehr, VersionRow};

/// The characters of an id's canonical text.
const ID_TEXT: usize = uuid::fmt::Hyphenated::LENGTH;

impl Builder<'_> {
    /// `e/ehr_id/value matches {…}` as a comparison of `ehr.id` with the ids of
    /// the list, or `None` for any other path and for a list that holds a value
    /// that is no string.
    ///
    /// The id's text is the canonical one, so a string in any other form equals
    /// no EHR and is left out.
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
            ids.extend(canonical(&text).map(uuid_value));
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
