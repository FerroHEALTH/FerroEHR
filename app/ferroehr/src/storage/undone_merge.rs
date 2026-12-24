// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions committed to a set of EHRs in a span of time, and what a person
//! decided on their objects (#8332).
//!
//! No openEHR spec governs the review of an undone merge: our own design.

use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;

/// One version committed in the span, with what is known of its object outside
/// it.
#[derive(Debug, Clone)]
pub struct WrittenVersion {
    /// The EHR it was committed to.
    pub ehr_id: EhrId,
    /// The object's kind, such as `COMPOSITION`.
    pub kind: String,
    /// Its versioned object.
    pub vo_id: VoId,
    /// Its `version_tree_id`, as `(trunk, branch_number, branch_version)`.
    pub tree: (i32, i32, i32),
    /// Its creating system.
    pub creating_system_id: String,
    /// When it was committed.
    pub committed_at: jiff_sqlx::Timestamp,
    /// The `AUDIT_DETAILS.change_type` code.
    pub change_type: Option<String>,
    /// The `AUDIT_DETAILS.system_id`.
    pub system_id: Option<String>,
    /// The `AUDIT_DETAILS.committer`, canonical JSON.
    pub committer: Option<String>,
    /// The body of a `COMPOSITION` that holds one, canonical JSON.
    pub body: Option<String>,
    /// Whether the object has a version from before the span, or from after it.
    pub mixed: bool,
    /// What was decided on the object: the decision, its reason, who and when.
    pub decided: Option<(String, String, String, jiff_sqlx::Timestamp)>,
}

/// The versions committed to one of `ehrs` from `from` until `until`, at most
/// `limit`: those of objects nobody decided on for the merge `merge` first, and
/// then by their commit time.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn written(
    pool: &PgPool,
    merge: Uuid,
    ehrs: &[EhrId],
    (from, until): (jiff_sqlx::Timestamp, jiff_sqlx::Timestamp),
    limit: i64,
) -> Result<Vec<WrittenVersion>, StorageError> {
    if ehrs.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = ehrs.iter().map(|ehr| ehr.0).collect();
    let rows = sqlx::query(
        "SELECT v.ehr_id, v.kind, v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
                v.creating_system_id, v.committed_at, a.change_type, a.system_id, \
                a.committer::text AS committer, \
                CASE WHEN v.kind = 'COMPOSITION' THEN v.body END AS body, \
                EXISTS (SELECT 1 FROM version o WHERE o.vo_id = v.vo_id \
                          AND (o.committed_at < $3 OR o.committed_at >= $4)) AS mixed, \
                d.decision, d.reason, d.decided_by, d.decided_at \
         FROM version v \
         LEFT JOIN commit_audit a ON a.id = v.commit_audit_id \
         LEFT JOIN undone_merge_decision d ON d.merge_id = $1 AND d.vo_id = v.vo_id \
         WHERE v.ehr_id = ANY($2) AND v.committed_at >= $3 AND v.committed_at < $4 \
         ORDER BY d.decided_at IS NOT NULL, v.committed_at, v.vo_id, v.sys_version LIMIT $5",
    )
    .bind(merge)
    .bind(&ids)
    .bind(from)
    .bind(until)
    .bind(limit)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            let decision: Option<String> = row.try_get("decision")?;
            let decided = match decision {
                Some(decision) => Some((
                    decision,
                    row.try_get("reason")?,
                    row.try_get("decided_by")?,
                    row.try_get("decided_at")?,
                )),
                None => None,
            };
            Ok(WrittenVersion {
                ehr_id: row.try_get("ehr_id")?,
                kind: row.try_get("kind")?,
                vo_id: row.try_get("vo_id")?,
                tree: (
                    row.try_get("trunk_version")?,
                    row.try_get("branch_number")?,
                    row.try_get("branch_version")?,
                ),
                creating_system_id: row.try_get("creating_system_id")?,
                committed_at: row.try_get("committed_at")?,
                change_type: row.try_get("change_type")?,
                system_id: row.try_get("system_id")?,
                committer: row.try_get("committer")?,
                body: row.try_get("body")?,
                mixed: row.try_get("mixed")?,
                decided,
            })
        })
        .collect()
}

/// Records on `tx` that `by` left the object `vo_id` of `ehr_id` where it
/// stands for the merge `merge`, for `reason`; `false` when it was decided on
/// before, which stays.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn leave(
    tx: &mut PgConnection,
    merge: Uuid,
    (ehr_id, vo_id): (EhrId, VoId),
    (by, reason): (&str, &str),
) -> Result<bool, StorageError> {
    let left = sqlx::query(
        "INSERT INTO undone_merge_decision (merge_id, ehr_id, vo_id, decision, reason, decided_by) \
         VALUES ($1, $2, $3, 'leave', $4, $5) ON CONFLICT DO NOTHING",
    )
    .bind(merge)
    .bind(ehr_id)
    .bind(vo_id)
    .bind(reason)
    .bind(by)
    .execute(&mut *tx)
    .await?;
    Ok(left.rows_affected() > 0)
}
