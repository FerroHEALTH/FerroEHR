// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PERSON`s no patient number finds until the Patient Identity Registry was
//! asked (#8881).
//!
//! While a store holds no patient identifier row of a `PERSON`, the identity feed
//! takes no number out of the body. A commit of the `PERSON` meanwhile writes the rows
//! of every number in the body, the one that was taken away too, so a row that is there
//! proves nothing. The refill of a store that lost rows therefore closes every `PERSON`
//! with a number, in its own transaction. After a change of the patient mapping
//! ([`crate::party_binding::store::lost`]) the rows that were there prove what they did, and
//! only a `PERSON` without one that the feed ties to a patient is closed. No openEHR spec
//! governs it: our own design.

use sqlx::PgConnection;

use crate::storage::error::StorageError;

/// Closes each `PERSON` without a patient number row, on the refill's `tx` before it
/// clears them, in a store the identity feed has written to; with `changed`, the patient
/// mapping is another one and those of them alone that the feed ties to a patient.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn mark(tx: &mut PgConnection, changed: bool) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO pmir_closed_number (person_id) \
         SELECT h.vo_id FROM vo_head h \
          WHERE h.kind = 'PERSON' \
            AND (EXISTS (SELECT FROM pmir_identity) OR EXISTS (SELECT FROM pmir_message)) \
            AND NOT EXISTS (SELECT FROM binding_patient_identifier b \
                             WHERE b.holder_id = h.vo_id AND b.sign_in IS NOT TRUE) \
            AND (NOT $1 OR EXISTS (SELECT FROM pmir_identity i WHERE i.person_id = h.vo_id)) \
         ON CONFLICT (person_id) DO UPDATE SET since = now(), asked_at = NULL, answer = NULL, \
           answers = 0, opened_at = NULL, opened_by = NULL, reason = NULL",
    )
    .bind(changed)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Opens each `PERSON` the refill wrote no number for, on its `tx` once it wrote them
/// all, and closes every other one when it wrote a number the store had lost, which none is
/// with `changed`; whether one is closed by this refill.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn settle(tx: &mut PgConnection, changed: bool) -> Result<bool, StorageError> {
    sqlx::query(
        "DELETE FROM pmir_closed_number c \
          WHERE NOT EXISTS (SELECT FROM binding_patient_identifier b \
                             WHERE b.holder_id = c.person_id AND b.sign_in IS NOT TRUE)",
    )
    .execute(&mut *tx)
    .await?;
    // NOTE: PostgreSQL 18 §9.9.5, now() is the start of the transaction, so these are the rows
    // `mark` wrote in this refill.
    let missed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM pmir_closed_number WHERE since = now())")
            .fetch_one(&mut *tx)
            .await?;
    if missed && !changed {
        sqlx::query(
            "INSERT INTO pmir_closed_number (person_id) \
             SELECT DISTINCT holder_id FROM binding_patient_identifier \
              WHERE sign_in IS NOT TRUE \
             ON CONFLICT (person_id) DO UPDATE SET since = now(), asked_at = NULL, \
               answer = NULL, answers = 0, opened_at = NULL, opened_by = NULL, reason = NULL",
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(missed)
}
