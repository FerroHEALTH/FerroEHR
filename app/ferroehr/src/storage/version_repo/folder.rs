// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored `FOLDER` a write replaces, and the place of a new hierarchy in
//! `EHR.folders`, on the write's own connection.
//! No openEHR spec governs the schema: our own design.

use sqlx::PgConnection;

use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// The canonical JSON text of the latest version of `vo_id`; `None` for a logical
/// deletion and for an object the store does not hold.
///
/// # Errors
/// Returns [`StorageError`] on a driver failure or a body that does not
/// inflate.
pub async fn current_body(
    conn: &mut PgConnection,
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

/// Append a new folder-hierarchy membership row for an EHR (RM ehr master04
/// §Folders; RM ehr EHR class `Directory_in_folders`).
///
/// `rank` is 1-based, append-only and never reused: the next rank is
/// `max(rank)+1` for this EHR. Called once per FOLDER *creation*. A rank another
/// transaction is taking is waited for, and once that one committed the next
/// statement sees it and takes the one after, so a hierarchy may be added "at
/// any time" (RM ehr master04 §Folders). No openEHR
/// spec governs the `ehr_folder` storage mechanism (our own design).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver/insert failure.
pub async fn insert_ehr_folder_rank(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    vo_id: VoId,
) -> Result<(), StorageError> {
    loop {
        let stored = sqlx::query(
            "INSERT INTO ehr_folder (ehr_id, rank, vo_id) VALUES \
             ($1, (SELECT COALESCE(MAX(rank), 0) + 1 FROM ehr_folder WHERE ehr_id = $1), $2) \
             ON CONFLICT (ehr_id, rank) DO NOTHING",
        )
        .bind(ehr_id)
        .bind(vo_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if stored > 0 {
            return Ok(());
        }
    }
}
