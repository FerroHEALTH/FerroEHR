// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored `FOLDER` a write replaces, and the place of a new hierarchy in
//! `EHR.folders`, on the write's own connection.
//! No openEHR spec governs the schema: our own design.

use sqlx::{PgConnection, Row as _};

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

/// The latest version of one `FOLDER` that is not deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentFolder {
    /// The versioned object.
    pub vo_id: VoId,
    /// The system that created the version.
    pub creating_system_id: String,
    /// Its place on the trunk.
    pub trunk_version: i32,
    /// Its canonical JSON text.
    pub body: String,
}

impl CurrentFolder {
    /// The `OBJECT_VERSION_ID` of the version (BASE `object_version_id.adoc`).
    #[must_use]
    pub fn version_uid(&self) -> String {
        format!(
            "{}::{}::{}",
            self.vo_id, self.creating_system_id, self.trunk_version
        )
    }
}

/// The latest version of the `FOLDER` `vo_id`; `None` where [`current_body`]
/// answers none.
///
/// # Errors
/// As [`current_body`].
pub async fn current_folder(
    conn: &mut PgConnection,
    vo_id: VoId,
) -> Result<Option<CurrentFolder>, StorageError> {
    let row = sqlx::query(
        "SELECT version.body, version.creating_system_id, version.trunk_version \
         FROM vo_head h \
         JOIN version ON version.vo_id = h.vo_id AND version.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1",
    )
    .bind(vo_id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let Some(body) = body_of(&row, "body")? else {
        return Ok(None);
    };
    Ok(Some(CurrentFolder {
        vo_id,
        creating_system_id: row.try_get("creating_system_id")?,
        trunk_version: row.try_get("trunk_version")?,
        body,
    }))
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
