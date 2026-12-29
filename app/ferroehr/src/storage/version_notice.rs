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
use crate::versioning::notice::{Notice, NoticedVersion};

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
    sqlx::query("INSERT INTO version_notice (vo_id, sys_version, notices) VALUES ($1, $2, $3)")
        .bind(vo_id)
        .bind(sys_version)
        .bind(Json(notices))
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// Records the notices of the imported `versions`, each found by its own
/// identity, in one statement; none runs when there are none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn record_imported(
    tx: &mut PgConnection,
    versions: &[NoticedVersion],
) -> Result<(), StorageError> {
    if versions.is_empty() {
        return Ok(());
    }
    let (mut trunks, mut branches, mut branch_versions) = (Vec::new(), Vec::new(), Vec::new());
    for version in versions {
        let (trunk, branch, branch_version) = version.tree.columns();
        trunks.push(trunk);
        branches.push(branch);
        branch_versions.push(branch_version);
    }
    let objects: Vec<uuid::Uuid> = versions.iter().map(|one| one.vo_id.0).collect();
    let systems: Vec<&str> = versions
        .iter()
        .map(|one| one.creating_system_id.as_str())
        .collect();
    let notices: Vec<Json<&[Notice]>> = versions
        .iter()
        .map(|one| Json(one.notices.as_slice()))
        .collect();
    sqlx::query(
        "INSERT INTO version_notice (vo_id, sys_version, notices) \
         SELECT v.vo_id, v.sys_version, n.notices \
         FROM unnest($1::uuid[], $2::text[], $3::int4[], $4::int4[], $5::int4[], $6::jsonb[]) \
             AS n (vo_id, creating_system_id, trunk_version, branch_number, branch_version, notices) \
         JOIN version v ON v.vo_id = n.vo_id AND v.creating_system_id = n.creating_system_id \
             AND v.trunk_version = n.trunk_version AND v.branch_number = n.branch_number \
             AND v.branch_version = n.branch_version",
    )
    .bind(objects)
    .bind(systems)
    .bind(trunks)
    .bind(branches)
    .bind(branch_versions)
    .bind(notices)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The notices of the version of `vo_id` that `system` created at `(trunk_version,
/// branch_number, branch_version)`, none for a version without a row.
///
/// Two systems may each hold a branch version of one number (RM common master06
/// §Distributed Versioning).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure or a row that does not read.
pub async fn of_version(
    pool: &PgPool,
    vo_id: VoId,
    (trunk, branch_number, branch_version): (i32, i32, i32),
    system: &str,
) -> Result<Vec<Notice>, StorageError> {
    let row: Option<Json<Vec<Notice>>> = sqlx::query_scalar(
        "SELECT n.notices FROM version v \
         JOIN version_notice n ON n.vo_id = v.vo_id AND n.sys_version = v.sys_version \
         WHERE v.vo_id = $1 AND v.trunk_version = $2 AND v.branch_number = $3 \
             AND v.branch_version = $4 AND lower(v.creating_system_id) = lower($5)",
    )
    .bind(vo_id)
    .bind(trunk)
    .bind(branch_number)
    .bind(branch_version)
    .bind(system)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    Ok(row.map_or_default(|Json(notices)| notices))
}
