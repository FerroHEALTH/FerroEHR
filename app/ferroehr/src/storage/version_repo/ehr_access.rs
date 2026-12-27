// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads of the `EHR_ACCESS` objects the access rules decide by.
//!
//! One EHR's current body on a commit's own transaction, and the EHRs that
//! hold none. No openEHR spec governs the storage SQL: our own design.

use sqlx::{PgPool, Row};

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// Every EHR that holds no `EHR_ACCESS` versioned object.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehrs_without_ehr_access(pool: &PgPool) -> Result<Vec<EhrId>, StorageError> {
    const SQL: &str = "SELECT e.id FROM ehr e WHERE NOT EXISTS \
                       (SELECT 1 FROM vo_head h WHERE h.ehr_id = e.id AND h.kind = 'EHR_ACCESS') \
                       ORDER BY e.id";
    Ok(sqlx::query_scalar(SQL)
        .fetch_all(&mut *acquire(pool).await?)
        .await?)
}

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
