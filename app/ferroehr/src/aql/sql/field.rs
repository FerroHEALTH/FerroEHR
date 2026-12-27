// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The metadata fields of a `VERSION` and of an `EHR` as values, each read as
//! the kind its place in the query needs. No openEHR spec governs the SQL
//! shapes: our own design.

use sea_query::Expr;

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{Coercion, EhrField, VersionField};
use crate::db::iden::Ehr;

use super::expr::{cast, col, version_field_expr};
use super::function::read_as;
use super::{Builder, ValueMode};

impl Builder<'_> {
    /// The metadata `field` of the version row `voa`, read in `mode`.
    ///
    /// A whole `DV_TEXT` of the commit audit compares by its `value`, and the
    /// whole committer by nothing: a `PARTY_PROXY` is no primitive and no
    /// `Ordered` value (QUERY master03 §Comparison operators, §ORDER BY).
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for a whole committer read as a value, and
    /// [`SqlError::MismatchedKind`] for a kind the field does not have.
    pub(super) fn version_field(
        &mut self,
        voa: &str,
        field: VersionField,
        mode: ValueMode,
    ) -> Result<Expr, AqlError> {
        let field = match (field, mode) {
            (field, ValueMode::Projection) => field,
            (VersionField::Description, _) => VersionField::DescriptionValue,
            (VersionField::CommitAuditReason, _) => VersionField::CommitAuditReasonValue,
            (VersionField::Committer, _) => {
                return Err(SqlError::Unsupported(
                    "a whole committer read as a value; name its `name` or its `external_ref`"
                        .to_owned(),
                )
                .into());
            }
            (field, _) => field,
        };
        let value = version_field_expr(voa, || self.ensure_audit(voa), field);
        field_as(value, field.coercion(), mode, "a VERSION attribute")
    }
}

/// The typed SQL for an EHR attribute (`ehr_id/value`, `time_created`,
/// `system_id`). RM 1.2.0 `EHR` (`docs/specs/openehr/RM/docs/ehr/`).
pub(super) fn ehr_field_expr(alias: &str, field: EhrField, system_id: &str) -> Expr {
    match field {
        EhrField::EhrId | EhrField::Whole => cast(col(alias, Ehr::Id), "text"),
        EhrField::TimeCreated => col(alias, Ehr::TimeCreated),
        EhrField::SystemId => Expr::val(system_id.to_owned()),
    }
}

/// The value of the EHR or version field `what`, a `held`, read in `mode`.
///
/// # Errors
/// [`SqlError::MismatchedKind`] for a kind the field does not have.
pub(super) fn field_as(
    value: Expr,
    held: Coercion,
    mode: ValueMode,
    what: &str,
) -> Result<Expr, AqlError> {
    match mode {
        ValueMode::Value(wanted) => read_as(value, held, wanted, what),
        ValueMode::RawText => read_as(value, held, Coercion::Text, what),
        ValueMode::Projection
        | ValueMode::Dated
        | ValueMode::RawNumeric
        | ValueMode::RawTemporal(_)
        | ValueMode::RawAmount => Ok(value),
    }
}
