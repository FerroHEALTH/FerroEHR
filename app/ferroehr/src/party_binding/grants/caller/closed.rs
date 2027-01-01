// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PERSON`s no patient number finds until the Patient Identity Registry was
//! asked (#8881).
//!
//! While a store holds no patient identifier row of a `PERSON`, the identity feed
//! takes no number out of the body. The refill that writes the rows again closes them,
//! in its own transaction. No openEHR spec governs it: our own design.

use sqlx::PgConnection;

use crate::storage::error::StorageError;

/// Closes each `PERSON` without a patient number row, on the refill's `tx` before it
/// clears them, in a store the identity feed has written to.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn mark(tx: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO pmir_closed_number (person_id) \
         SELECT h.vo_id FROM vo_head h \
          WHERE h.kind = 'PERSON' \
            AND (EXISTS (SELECT FROM pmir_identity) OR EXISTS (SELECT FROM pmir_message)) \
            AND NOT EXISTS (SELECT FROM binding_patient_identifier b \
                             WHERE b.holder_id = h.vo_id AND b.sign_in IS NOT TRUE) \
         ON CONFLICT (person_id) DO UPDATE SET since = now(), asked_at = NULL, answer = NULL, \
           opened_at = NULL, opened_by = NULL, reason = NULL",
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Opens each `PERSON` the refill wrote no number for, on its `tx` once it wrote them
/// all; whether any stays closed.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn keep_written(tx: &mut PgConnection) -> Result<bool, StorageError> {
    sqlx::query(
        "DELETE FROM pmir_closed_number c \
          WHERE NOT EXISTS (SELECT FROM binding_patient_identifier b \
                             WHERE b.holder_id = c.person_id AND b.sign_in IS NOT TRUE)",
    )
    .execute(&mut *tx)
    .await?;
    Ok(
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pmir_closed_number WHERE opened_at IS NULL)",
        )
        .fetch_one(&mut *tx)
        .await?,
    )
}
