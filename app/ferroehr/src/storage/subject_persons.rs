// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the `PERSON` a subject reference names is served, read on the party
//! pool.
//!
//! No openEHR spec governs how a subject is resolved to a party: our own
//! design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::storage::error::StorageError;

/// Whether `vo_id` is a `PERSON` that is neither deleted nor restricted, read
/// on `conn`; an archived one is one like any other.
///
/// # Errors
/// [`StorageError::Database`] when the read fails.
pub async fn is_served_person(conn: &mut PgConnection, vo_id: Uuid) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1 AND h.kind = 'PERSON' AND h.restricted_at IS NULL \
           AND v.body IS NOT NULL)",
    )
    .bind(vo_id)
    .fetch_one(&mut *conn)
    .await?)
}
