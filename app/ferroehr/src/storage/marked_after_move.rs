// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The marks somebody sets on a document after it was moved to another record (#8907).
//!
//! A mark stays on the document it names, whose earlier versions it covers, and the copy
//! does not get it. The row of the move (`undone_merge_decision`) has what is still to do on
//! the copy, until somebody sets it there or dismisses it. No openEHR spec governs it: our
//! own design.

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;

/// A mark on one document that its copy does not get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentMark {
    /// A restriction of processing (GDPR Art. 18).
    Restriction,
    /// A hold from disposal (EPDV Art. 10).
    RetentionHold,
    /// A professional's hold on the patient's own access (EHDS Art. 3(3)).
    AccessDelay,
}

impl DocumentMark {
    /// The word it is stored and listed with.
    const fn code(self) -> &'static str {
        match self {
            Self::Restriction => "restriction",
            Self::RetentionHold => "retention-hold",
            Self::AccessDelay => "access-delay",
        }
    }
}

/// Where a moved document is now.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Copied {
    /// The record it is in.
    pub ehr_id: EhrId,
    /// The version it became there.
    pub version_uid: String,
}

/// Notes on `tx`, which has set `mark` on the document `vo_id`, that its copy does not have
/// it, and answers where the copy is; `None` for a document that was not moved. A `mark` on
/// the copy itself ends what was noted for the documents it was before.
///
/// The mark is written first: it waits for a move under way, which this read then sees.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn marked(
    tx: &mut PgConnection,
    vo_id: VoId,
    mark: DocumentMark,
) -> Result<Option<Copied>, StorageError> {
    let copied: Option<Copied> = sqlx::query_as(
        "WITH RECURSIVE gone AS ( \
            SELECT u.to_ehr_id, u.moved_to, 1 AS hop \
              FROM vo_head h JOIN undone_merge_decision u ON u.ehr_id = h.ehr_id AND u.vo_id = h.vo_id \
             WHERE h.vo_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
            UNION ALL \
            SELECT u.to_ehr_id, u.moved_to, g.hop + 1 \
              FROM gone g JOIN undone_merge_decision u ON u.ehr_id = g.to_ehr_id \
               AND u.vo_id::text = split_part(g.moved_to, '::', 1) \
             WHERE u.decision = 'move' AND u.moved_to IS NOT NULL), \
         copy AS (SELECT g.to_ehr_id AS ehr_id, g.moved_to AS version_uid, h.vo_id, \
                h.retention_hold_at IS NOT NULL AS held \
           FROM gone g JOIN vo_head h ON h.ehr_id = g.to_ehr_id \
            AND h.vo_id::text = split_part(g.moved_to, '::', 1) \
          ORDER BY g.hop DESC LIMIT 1), \
         noted AS (UPDATE undone_merge_decision u SET not_on_copy = array_append(u.not_on_copy, $2) \
           FROM copy c \
          WHERE u.vo_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
            AND $2 <> ALL (u.not_on_copy) \
            AND NOT CASE $2 \
                WHEN 'retention-hold' THEN c.held \
                WHEN 'restriction' THEN EXISTS (SELECT FROM restriction r \
                      WHERE r.ehr_id = c.ehr_id AND r.vo_id = c.vo_id AND r.lifted_at IS NULL \
                        AND r.follows IS NULL) \
                ELSE EXISTS (SELECT FROM access_delay d \
                      WHERE d.ehr_id = c.ehr_id AND d.vo_id = c.vo_id AND d.released_at IS NULL \
                        AND d.basis = 'professional' AND d.withheld_until > now()) END) \
         SELECT ehr_id, version_uid FROM copy",
    )
    .bind(vo_id)
    .bind(mark.code())
    .fetch_optional(&mut *tx)
    .await?;
    if copied.is_none() {
        sqlx::query(
            "WITH RECURSIVE was AS ( \
                SELECT u.ehr_id, u.vo_id FROM vo_head h \
                  JOIN undone_merge_decision u ON u.to_ehr_id = h.ehr_id \
                   AND split_part(u.moved_to, '::', 1) = h.vo_id::text \
                 WHERE h.vo_id = $1 AND u.decision = 'move' \
                UNION \
                SELECT u.ehr_id, u.vo_id FROM was w \
                  JOIN undone_merge_decision u ON u.to_ehr_id = w.ehr_id \
                   AND split_part(u.moved_to, '::', 1) = w.vo_id::text \
                 WHERE u.decision = 'move') \
             UPDATE undone_merge_decision u SET not_on_copy = array_remove(u.not_on_copy, $2) \
               FROM was w WHERE u.ehr_id = w.ehr_id AND u.vo_id = w.vo_id \
                AND $2 = ANY (u.not_on_copy)",
        )
        .bind(vo_id)
        .bind(mark.code())
        .execute(&mut *tx)
        .await?;
    }
    Ok(copied)
}

/// A moved document with marks its copy does not have.
#[derive(Debug, sqlx::FromRow)]
pub struct Uncovered {
    /// The document that was moved.
    pub object: Uuid,
    /// The record it was moved from.
    pub ehr_id: EhrId,
    /// The marks still to set on the copy, by their words.
    pub marks: Vec<String>,
    /// The record the copy is in.
    pub copy_ehr_id: EhrId,
    /// The version the document became there.
    pub copy_version: String,
    /// When an operator dismissed the earlier ones.
    pub dismissed_at: Option<jiff_sqlx::Timestamp>,
    /// That operator.
    pub dismissed_by: Option<String>,
    /// Who decided it, by name and role.
    pub dismissed_said_by: Option<String>,
    /// Why; `None` also once an erasure took it out.
    pub dismissed_reason: Option<String>,
}

/// The documents moved for the merge or the question `merge` that have marks their copies do
/// not have, or had and somebody dismissed them. A mark that is lifted or has run out on the
/// document itself is not among them.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn uncovered(pool: &PgPool, merge: Uuid) -> Result<Vec<Uncovered>, StorageError> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE gone AS ( \
            SELECT u.merge_id, u.vo_id, u.to_ehr_id, u.moved_to, 1 AS hop \
              FROM undone_merge_decision u \
             WHERE u.merge_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
               AND (u.not_on_copy <> '{}' OR u.dismissed_at IS NOT NULL) \
            UNION ALL \
            SELECT g.merge_id, g.vo_id, u.to_ehr_id, u.moved_to, g.hop + 1 \
              FROM gone g JOIN undone_merge_decision u ON u.ehr_id = g.to_ehr_id \
               AND u.vo_id::text = split_part(g.moved_to, '::', 1) \
             WHERE u.decision = 'move' AND u.moved_to IS NOT NULL), \
         copy AS (SELECT DISTINCT ON (vo_id) merge_id, vo_id, to_ehr_id, moved_to \
           FROM gone ORDER BY vo_id, hop DESC), \
         open AS (SELECT u.*, c.to_ehr_id AS copy_ehr_id, c.moved_to AS copy_version, \
                ARRAY(SELECT m FROM unnest(u.not_on_copy) m WHERE CASE m \
                    WHEN 'retention-hold' THEN h.retention_hold_at IS NOT NULL \
                    WHEN 'restriction' THEN EXISTS (SELECT FROM restriction r \
                          WHERE r.ehr_id = u.ehr_id AND r.vo_id = u.vo_id AND r.lifted_at IS NULL \
                            AND r.follows IS NULL) \
                    ELSE EXISTS (SELECT FROM access_delay d \
                          WHERE d.ehr_id = u.ehr_id AND d.vo_id = u.vo_id \
                            AND d.released_at IS NULL AND d.withheld_until > now()) END \
                  ORDER BY m) AS marks \
           FROM undone_merge_decision u JOIN copy c USING (merge_id, vo_id) \
           JOIN vo_head h ON h.vo_id = u.vo_id) \
         SELECT vo_id AS object, ehr_id, marks, copy_ehr_id, copy_version, dismissed_at, \
                dismissed_by, dismissed_said_by, dismissed_reason \
           FROM open WHERE marks <> '{}' OR dismissed_at IS NOT NULL ORDER BY vo_id",
    )
    .bind(merge)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// Dismisses on `tx` what the copy of the document `object` does not have, as `operator`
/// carries out because `said_by` decided it for `reason`; the record it was moved from, or
/// `None` when nothing is noted for it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn dismiss(
    tx: &mut PgConnection,
    (merge, object): (Uuid, Uuid),
    (operator, said_by, reason): (&str, Option<&str>, &str),
) -> Result<Option<EhrId>, StorageError> {
    Ok(sqlx::query_scalar(
        "UPDATE undone_merge_decision SET not_on_copy = '{}', dismissed_at = now(), \
                dismissed_by = $3, dismissed_said_by = $4, dismissed_reason = $5 \
          WHERE merge_id = $1 AND vo_id = $2 AND decision = 'move' AND not_on_copy <> '{}' \
         RETURNING ehr_id",
    )
    .bind(merge)
    .bind(object)
    .bind(operator)
    .bind(said_by)
    .bind(reason)
    .fetch_optional(tx)
    .await?)
}
