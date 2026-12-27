// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored `FOLDER` a write replaces, read on the write's own connection.
//! No openEHR spec governs the schema: our own design.

use crate::ids::VoId;
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// The canonical JSON text of the latest version of `vo_id`; `None` for a logical
/// deletion and for an object the store does not hold.
///
/// # Errors
/// Returns [`StorageError`] on a driver failure or a body that does not
/// inflate.
pub async fn current_body(
    conn: &mut sqlx::PgConnection,
    vo_id: VoId,
) -> Result<Option<String>, StorageError> {
    let row = sqlx::query(
        "SELECT version.body \
         FROM vo_head h \
         JOIN version ON version.vo_id = h.vo_id AND version.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1",
    )
    .bind(vo_id)
    .fetch_optional(conn)
    .await?;
    match row {
        Some(row) => body_of(&row, "body"),
        None => Ok(None),
    }
}
