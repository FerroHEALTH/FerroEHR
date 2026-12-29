// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The metadata fields of a `VERSION` and of an `EHR` as values, each read as
//! the kind its place in the query needs. No openEHR spec governs the SQL
//! shapes: our own design.

use sea_query::{CaseStatement, Expr, ExprTrait as _};

use crate::aql::error::{AqlError, SqlError};
use crate::aql::ir::{Coercion, EhrField, VersionField};
use crate::db::iden::{CommitAudit, Ehr, VersionRow};

use super::expr::{cast, col, version_field_expr};
use super::from::BoundTable;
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
        let left_bound = self.branch_bound(voa);
        if left_bound && reads_audit(field) && !self.audit_alias.contains_key(voa) {
            let audit = self.left_bind_rows(BoundTable::Audit, |_, inner| {
                Ok(vec![
                    col(inner, CommitAudit::Id).eq(col(voa, VersionRow::CommitAuditId)),
                ])
            })?;
            self.audit_alias.insert(voa.to_owned(), audit);
        }
        let mut value = version_field_expr(voa, || self.ensure_audit(voa), field);
        if left_bound
            && matches!(
                field,
                VersionField::ChangeTypeTerminology | VersionField::LifecycleStateTerminology
            )
        {
            // What every version falls back on is no value of a branch that bound none.
            value = CaseStatement::new()
                .case(col(voa, VersionRow::VoId).is_not_null(), value)
                .into();
        }
        field_as(value, field.coercion(), mode, "a VERSION attribute")
    }
}

/// Whether `field` is read off the commit audit of its version.
pub(super) fn reads_audit(field: VersionField) -> bool {
    let mut read = false;
    let audit = || {
        read = true;
        String::new()
    };
    drop(version_field_expr("", audit, field));
    read
}

/// The typed SQL for an EHR attribute (`ehr_id/value`, `time_created`,
/// `system_id`). RM 1.2.0 `EHR` (`docs/specs/openehr/RM/docs/ehr/`).
pub(super) fn ehr_field_expr(alias: &str, field: EhrField) -> Expr {
    match field {
        EhrField::EhrId | EhrField::Whole => cast(col(alias, Ehr::Id), "text"),
        EhrField::TimeCreated => col(alias, Ehr::TimeCreated),
        EhrField::SystemId => col(alias, Ehr::SystemId),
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
        ValueMode::Projection | ValueMode::Dated | ValueMode::Raw(_) => Ok(value),
    }
}
