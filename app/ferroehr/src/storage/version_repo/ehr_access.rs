// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads of the `EHR_ACCESS` objects the access rules decide by.
//!
//! No openEHR spec governs the storage SQL: our own design.

use std::collections::BTreeSet;

use sqlx::Row;

use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// The current `EHR_ACCESS` body of `ehr_id` as canonical JSON text, read on
/// the commit's own transaction; `None` when the EHR has none or its current
/// version is a logical deletion, which has no body.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn current_ehr_access_body(
    conn: &mut sqlx::PgConnection,
    ehr_id: EhrId,
) -> Result<Option<String>, StorageError> {
    const SQL: &str = "SELECT version.body \
                       FROM vo_head h \
                       JOIN version ON version.vo_id = h.vo_id AND version.sys_version = h.trunk_head_sys_version \
                       WHERE h.ehr_id = $1 AND h.kind = 'EHR_ACCESS'";
    let row = sqlx::query(SQL).bind(ehr_id).fetch_optional(conn).await?;
    Ok(match row {
        Some(row) => body_of(&row, "body")?,
        None => None,
    })
}

/// The current `EHR_ACCESS` version of an EHR, as the projection reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentAccess {
    /// The EHR.
    pub ehr_id: EhrId,
    /// Its `EHR_ACCESS` versioned object.
    pub vo_id: VoId,
    /// The storage ordinal of the latest version.
    pub sys_version: i32,
    /// The canonical JSON text; `None` for a logical deletion.
    pub body: Option<String>,
}

/// The current `EHR_ACCESS` version of `ehr_id`, read on `conn`; `None` when
/// the EHR has none.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn current_ehr_access(
    conn: &mut sqlx::PgConnection,
    ehr_id: EhrId,
) -> Result<Option<CurrentAccess>, StorageError> {
    const SQL: &str = "SELECT h.ehr_id, h.vo_id, h.trunk_head_sys_version AS sys_version, \
                              version.body \
                       FROM vo_head h \
                       JOIN version ON version.vo_id = h.vo_id \
                            AND version.sys_version = h.trunk_head_sys_version \
                       WHERE h.ehr_id = $1 AND h.kind = 'EHR_ACCESS'";
    let row = sqlx::query(SQL).bind(ehr_id).fetch_optional(conn).await?;
    row.as_ref().map(current_of).transpose()
}

/// Every EHR's current `EHR_ACCESS` version whose body names `settings`,
/// read on `conn`, ordered by EHR; the text match on the inflated body only
/// prefilters.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn every_current_with_settings(
    conn: &mut sqlx::PgConnection,
) -> Result<Vec<CurrentAccess>, StorageError> {
    const SQL: &str = "SELECT h.ehr_id, h.vo_id, h.trunk_head_sys_version AS sys_version, \
                              version.body \
                       FROM vo_head h \
                       JOIN version ON version.vo_id = h.vo_id \
                            AND version.sys_version = h.trunk_head_sys_version \
                       WHERE h.kind = 'EHR_ACCESS' \
                       ORDER BY h.ehr_id";
    let rows = sqlx::query(SQL).fetch_all(conn).await?;
    let mut found = Vec::new();
    for row in &rows {
        let current = current_of(row)?;
        if current
            .body
            .as_deref()
            .is_some_and(|body| body.contains("\"settings\""))
        {
            found.push(current);
        }
    }
    Ok(found)
}

/// One row of a read of the current `EHR_ACCESS` versions.
fn current_of(row: &sqlx::postgres::PgRow) -> Result<CurrentAccess, StorageError> {
    Ok(CurrentAccess {
        ehr_id: row.try_get("ehr_id")?,
        vo_id: row.try_get("vo_id")?,
        sys_version: row.try_get("sys_version")?,
        body: body_of(row, "body")?,
    })
}

/// The `EHR_ACCESS` objects of `ehrs`.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn settings_objects(
    conn: &mut sqlx::PgConnection,
    ehrs: &[EhrId],
) -> Result<BTreeSet<VoId>, StorageError> {
    let ids: Vec<uuid::Uuid> = ehrs.iter().map(|ehr_id| ehr_id.0).collect();
    let found: Vec<VoId> = sqlx::query_scalar(
        "SELECT vo_id FROM vo_head WHERE ehr_id = ANY($1) AND kind = 'EHR_ACCESS'",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(found.into_iter().collect())
}
