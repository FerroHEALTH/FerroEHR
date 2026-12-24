// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `version_notice` row I/O: what a commit accepted without anyone checking
//! it, one row per version that has any (#8189).
//!
//! The row is written in the transaction of its version, by a statement of its
//! own that runs only when there is something to write, so every other commit
//! runs the statements it ran before. No openEHR spec governs notices: our own
//! design.

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};

use crate::db::acquire::acquire;
use crate::ids::VoId;
use crate::storage::error::StorageError;
use crate::versioning::notice::Notice;

/// Records `notices` of the version `sys_version` of `vo_id`, with no
/// statement when there are none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn record(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
    notices: &[Notice],
) -> Result<(), StorageError> {
    if notices.is_empty() {
        return Ok(());
    }
    // The version row is new, so it is in the hot tier the column defaults to.
    sqlx::query("INSERT INTO version_notice (vo_id, sys_version, notices) VALUES ($1, $2, $3)")
        .bind(vo_id)
        .bind(sys_version)
        .bind(Json(notices))
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// The notices of the version of `vo_id` at `(trunk_version, branch_number,
/// branch_version)`, none for a version without a row.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a row that does not read.
pub async fn of_version(
    pool: &PgPool,
    vo_id: VoId,
    (trunk, branch_number, branch_version): (i32, i32, i32),
) -> Result<Vec<Notice>, StorageError> {
    let row: Option<Json<Vec<Notice>>> = sqlx::query_scalar(
        "SELECT n.notices FROM version v \
         JOIN version_notice n \
             ON n.tier = v.tier AND n.vo_id = v.vo_id AND n.sys_version = v.sys_version \
         WHERE v.vo_id = $1 AND v.trunk_version = $2 AND v.branch_number = $3 \
             AND v.branch_version = $4",
    )
    .bind(vo_id)
    .bind(trunk)
    .bind(branch_number)
    .bind(branch_version)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    Ok(row.map(|Json(notices)| notices).unwrap_or_default())
}
