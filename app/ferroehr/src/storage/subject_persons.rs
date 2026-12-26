// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O of the `PERSON` a subject reference names, read on the party pool.
//!
//! The clinical read carries the reference and these take it as identifiers,
//! so the two pools never meet in one statement. No openEHR spec governs how
//! a subject is resolved to a party: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;

/// The `PERSON` that `subject` names by a `record_subject` element, read on
/// `conn` on `uq_binding_record_subject`.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn record_subject_holder(
    conn: &mut PgConnection,
    subject: &EhrSubject,
) -> Result<Option<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT holder_id FROM binding_record_subject \
         WHERE namespace = $1 AND subject_id = $2 AND lifecycle_state IN ('532', '553')",
    )
    .bind(&subject.namespace)
    .bind(&subject.id)
    .fetch_optional(&mut *conn)
    .await?)
}

/// The current body of each of `vo_ids` that is a `PERSON` that is neither
/// deleted nor restricted, read on `conn`; an archived one is one like any
/// other.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn person_bodies(
    conn: &mut PgConnection,
    vo_ids: &[Uuid],
) -> Result<Vec<(Uuid, String)>, StorageError> {
    if vo_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT h.vo_id, v.body FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = ANY($1) AND h.kind = 'PERSON' AND h.restricted_at IS NULL \
           AND v.body IS NOT NULL",
    )
    .bind(vo_ids)
    .fetch_all(&mut *conn)
    .await?)
}
