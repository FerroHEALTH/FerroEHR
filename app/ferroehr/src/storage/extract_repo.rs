// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads behind an EHR Extract: which version containers of an EHR it may
//! carry, their kinds, and the stored versions of each.
//!
//! A restricted object is never carried (GDPR Art. 18(2),
//! `docs/law/eu/gdpr/text.html`); an object under an EHDS Art. 8 restriction,
//! or withheld from the person under Art. 3(3), is left out while the caller
//! enforces it (`docs/law/eu/ehds/text.html`). No openEHR spec governs the
//! SQL: our own design.

use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::access_facts::{HeadFacts, with_episodes};
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;
use crate::versioning::object_version_id::TreeId;

/// Which access marks a read honours besides the restriction register, which
/// it always honours, and the access evaluator's decision, which it always
/// applies ([`crate::storage::access_facts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enforced {
    /// The EHDS Art. 3(3) delay of the person's own access
    /// (`vo_head.person_withheld_until`).
    pub access_delay: bool,
}

/// Every version container of `ehr_id` the extract may carry, with its kind,
/// in id order.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn ehr_objects(
    pool: &PgPool,
    ehr_id: EhrId,
    enforced: Enforced,
) -> Result<Vec<(VoId, String)>, StorageError> {
    macro_rules! objects_sql {
        ($($facts:ident)?) => {
            concat!(
                "SELECT version.vo_id, version.kind, ",
                head_facts!($($facts)?),
                " FROM version \
                 JOIN vo_head h ON h.vo_id = version.vo_id \
                 AND h.trunk_head_sys_version = version.sys_version \
                 WHERE version.ehr_id = $1 AND h.restricted_at IS NULL \
                 AND (NOT $2 OR (h.person_withheld_until > now()) IS NOT TRUE) ORDER BY version.vo_id"
            )
        };
    }
    let rows = sqlx::query(with_episodes(objects_sql!(), objects_sql!(episodes)))
        .bind(ehr_id)
        .bind(enforced.access_delay)
        .fetch_all(&mut *acquire(pool).await?)
        .await?;
    let mut objects = Vec::with_capacity(rows.len());
    for row in &rows {
        let vo_id: VoId = row.try_get("vo_id")?;
        if HeadFacts::read(row, vo_id)?.admitted() {
            objects.push((vo_id, row.try_get("kind")?));
        }
    }
    Ok(objects)
}

/// The kind of the version container `vo_id` of `ehr_id`, or `None` when the
/// extract may not carry it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn ehr_object_kind(
    pool: &PgPool,
    ehr_id: EhrId,
    vo_id: VoId,
    enforced: Enforced,
) -> Result<Option<String>, StorageError> {
    macro_rules! kind_sql {
        ($($facts:ident)?) => {
            concat!(
                "SELECT version.kind, ",
                head_facts!($($facts)?),
                " FROM version \
                 JOIN vo_head h ON h.vo_id = version.vo_id \
                 AND h.trunk_head_sys_version = version.sys_version \
                 WHERE version.vo_id = $1 AND version.ehr_id = $2 AND h.restricted_at IS NULL \
                 AND (NOT $3 OR (h.person_withheld_until > now()) IS NOT TRUE)"
            )
        };
    }
    let row = sqlx::query(with_episodes(kind_sql!(), kind_sql!(episodes)))
        .bind(vo_id)
        .bind(ehr_id)
        .bind(enforced.access_delay)
        .fetch_optional(&mut *acquire(pool).await?)
        .await?;
    match row {
        Some(row) if HeadFacts::read(&row, vo_id)?.admitted() => Ok(Some(row.try_get("kind")?)),
        _ => Ok(None),
    }
}

/// The part of an `EHR_ACCESS` body [`ehr_access_excluded`] reads: whether
/// its settings name exclusions.
#[derive(serde::Deserialize)]
struct AccessSettings {
    settings: Option<Excluding>,
}

/// The exclusions of an `EHR_ACCESS` body's settings, present or not.
#[derive(serde::Deserialize)]
struct Excluding {
    exclusions: Option<serde::de::IgnoredAny>,
}

/// Whether a version of the `EHR_ACCESS` of `ehr_id` carries the
/// controller's exclusions in its settings, which only the controller reads.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure;
/// [`StorageError::BodyInflate`] or [`StorageError::BodyDecode`] for a
/// stored body that does not read.
pub async fn ehr_access_excluded(pool: &PgPool, ehr_id: EhrId) -> Result<bool, StorageError> {
    let rows = sqlx::query(
        "SELECT v.body FROM version v WHERE v.ehr_id = $1 AND v.kind = 'EHR_ACCESS' \
         AND v.body IS NOT NULL",
    )
    .bind(ehr_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    for row in &rows {
        let Some(text) = body_of(row, "body")? else {
            continue;
        };
        let body: AccessSettings =
            serde_json::from_str(&text).map_err(StorageError::body_decode)?;
        if body
            .settings
            .is_some_and(|settings| settings.exclusions.is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A stored version's place in its container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlace {
    /// Its commit ordinal.
    pub sys_version: i32,
    /// Its place in the version tree.
    pub(crate) tree: TreeId,
    /// The system that created it.
    pub system: String,
    /// Whether it was copied from another system.
    pub imported: bool,
    /// Whether it is the latest version, the one the head row names.
    pub is_latest: bool,
}

/// The place of every version of a container, in the order of their ordinals.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn version_places(pool: &PgPool, vo_id: VoId) -> Result<Vec<StoredPlace>, StorageError> {
    let rows = sqlx::query(
        "SELECT sys_version, trunk_version, branch_number, branch_version, creating_system_id, \
                wrapped_original IS NOT NULL AS imported, EXISTS(SELECT 1 FROM vo_head h \
             WHERE h.vo_id = version.vo_id \
               AND h.trunk_head_sys_version = version.sys_version) AS is_latest \
         FROM version WHERE vo_id = $1 ORDER BY sys_version",
    )
    .bind(vo_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(StoredPlace {
                sys_version: r.try_get("sys_version")?,
                tree: TreeId::from_columns(
                    r.try_get("trunk_version")?,
                    r.try_get("branch_number")?,
                    r.try_get("branch_version")?,
                ),
                system: r.try_get("creating_system_id")?,
                imported: r.try_get("imported")?,
                is_latest: r.try_get("is_latest")?,
            })
        })
        .collect()
}

/// The stored-version count of each of `vo_ids` that has a version, in one
/// statement.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn version_counts(
    pool: &PgPool,
    vo_ids: &[VoId],
) -> Result<Vec<(VoId, i64)>, StorageError> {
    if vo_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = vo_ids.iter().map(|v| v.0).collect();
    let rows = sqlx::query(
        "SELECT vo_id, count(*) AS n FROM version WHERE vo_id = ANY($1) GROUP BY vo_id",
    )
    .bind(&ids)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("vo_id")?, r.try_get("n")?)))
        .collect()
}
