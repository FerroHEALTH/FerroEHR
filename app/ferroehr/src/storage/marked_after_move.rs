// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The marks somebody sets on a document after it was moved to another record (#8907).
//!
//! A mark stays on the document it names, whose earlier versions it covers, and the copy
//! does not get it, but for a hold on the patient's own access, set before the move or after. The row of the move (`undone_merge_decision`) has what is still to do on
//! the copy, until somebody sets it there or dismisses it. No openEHR spec governs it: our
//! own design.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::access_delay::hold_alike;
use crate::storage::error::StorageError;

/// A mark on one document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentMark {
    /// A restriction of processing (GDPR Art. 18).
    Restriction,
    /// A hold from disposal (EPDV Art. 10).
    RetentionHold,
    /// A professional's hold on the patient's own access (EHDS Art. 3(3)), and the hours the
    /// register lets one last; `None` where it is off.
    AccessDelay(Option<i32>),
}

impl DocumentMark {
    /// The word it is stored and listed with.
    const fn code(self) -> &'static str {
        match self {
            Self::Restriction => "restriction",
            Self::RetentionHold => "retention-hold",
            Self::AccessDelay(_) => "access-delay",
        }
    }
}

/// Where a moved document is now.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Copied {
    /// The record it is in.
    pub ehr_id: EhrId,
    /// The object it is there.
    pub vo_id: VoId,
    /// The version it became there.
    pub version_uid: String,
    /// Whether the mark, a hold on the patient's own access, was placed on it as well.
    #[sqlx(skip)]
    pub held: bool,
}

/// Locks the record of the document `vo_id` and, when it was moved, the one its copy is in,
/// before a hold is written: a move and an erasure lock their records first too, by id.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn lock_records(tx: &mut PgConnection, vo_id: VoId) -> Result<(), StorageError> {
    let copy = copy_of(&mut *tx, vo_id).await?;
    sqlx::query(
        "SELECT FROM ehr WHERE id IN ((SELECT ehr_id FROM vo_head WHERE vo_id = $1), $2) \
          ORDER BY id FOR NO KEY UPDATE",
    )
    .bind(vo_id)
    .bind(copy.map(|copy| copy.ehr_id))
    .execute(tx)
    .await?;
    Ok(())
}

/// Where the last copy of the document `vo_id` is; `None` when it was not moved.
async fn copy_of(tx: &mut PgConnection, vo_id: VoId) -> Result<Option<Copied>, StorageError> {
    Ok(sqlx::query_as(
        "WITH RECURSIVE gone AS ( \
            SELECT u.to_ehr_id, u.moved_to, 1 AS hop \
              FROM vo_head h JOIN undone_merge_decision u ON u.ehr_id = h.ehr_id AND u.vo_id = h.vo_id \
             WHERE h.vo_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
            UNION ALL \
            SELECT u.to_ehr_id, u.moved_to, g.hop + 1 \
              FROM gone g JOIN undone_merge_decision u ON u.ehr_id = g.to_ehr_id \
               AND u.vo_id::text = split_part(g.moved_to, '::', 1) \
             WHERE u.decision = 'move' AND u.moved_to IS NOT NULL) \
         SELECT g.to_ehr_id AS ehr_id, h.vo_id, g.moved_to AS version_uid \
           FROM gone g JOIN vo_head h ON h.ehr_id = g.to_ehr_id \
            AND h.vo_id::text = split_part(g.moved_to, '::', 1) \
          ORDER BY g.hop DESC LIMIT 1",
    )
    .bind(vo_id)
    .fetch_optional(tx)
    .await?)
}

/// Notes that the copy of the document `vo_id` does not have `mark`, which `tx` has set.
///
/// It answers where the copy is, and `None` for a document that was not moved. A `mark` on
/// the copy itself ends what was noted for the documents it was before. A hold on the
/// patient's own access is placed on the copy here, until the same time or the copy's own
/// limit, unless it was explained there: it closes nothing to care, and once the patient has
/// read the copy nobody can undo that.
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
    let Some(mut copied) = copy_of(&mut *tx, vo_id).await? else {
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
        .execute(tx)
        .await?;
        return Ok(None);
    };
    if let DocumentMark::AccessDelay(hours) = mark {
        let copy = (copied.ehr_id, copied.vo_id);
        let until = hold_alike(&mut *tx, (vo_id, None), copy, hours).await?;
        copied.held = until.is_some();
        if copied.held {
            note_held_copy(tx, (vo_id, None), copy.1).await?;
        }
        return Ok(Some(copied));
    }
    sqlx::query(
        "UPDATE undone_merge_decision u SET not_on_copy = array_append(u.not_on_copy, $2) \
          WHERE u.vo_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
            AND $2 <> ALL (u.not_on_copy) \
            AND NOT CASE $2 \
                WHEN 'retention-hold' THEN EXISTS (SELECT FROM vo_head h \
                      WHERE h.vo_id = $4 AND h.retention_hold_at IS NOT NULL) \
                ELSE EXISTS (SELECT FROM restriction r \
                      WHERE r.ehr_id = $3 AND r.vo_id = $4 AND r.lifted_at IS NULL \
                        AND r.follows IS NULL) END",
    )
    .bind(vo_id)
    .bind(mark.code())
    .bind(copied.ehr_id)
    .bind(copied.vo_id)
    .execute(tx)
    .await?;
    Ok(Some(copied))
}

/// Holds `copy` from its patient as [`hold_alike`] says; whether a hold was placed here.
///
/// The moves of `from` and `original` note until when the copy is held, by its category too.
///
/// `hours` is how long the register lets one last; `None` where it is off. The moves are kept
/// already on `tx`, which holds the locks of a move.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn hold_goes_along(
    tx: &mut PgConnection,
    (from, original): (VoId, Option<VoId>),
    copy: (EhrId, VoId),
    hours: Option<i32>,
) -> Result<bool, StorageError> {
    let placed = hold_alike(&mut *tx, (from, original), copy, hours).await?;
    note_held_copy(tx, (from, original), copy.1).await?;
    Ok(placed.is_some())
}

/// Notes on the moves of `from` and `original` until when their `copy` is held from its patient,
/// when it is.
async fn note_held_copy(
    tx: &mut PgConnection,
    (from, original): (VoId, Option<VoId>),
    copy: VoId,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE undone_merge_decision u SET copy_held_until = held.until \
           FROM (SELECT max(d.withheld_until) AS until FROM access_delay d \
                  WHERE d.vo_id = $3 AND d.released_at IS NULL \
                    AND d.withheld_until > now()) AS held \
          WHERE u.vo_id IN ($1, $2) AND u.decision = 'move' AND u.moved_to IS NOT NULL \
            AND held.until IS NOT NULL",
    )
    .bind(from)
    .bind(original)
    .bind(copy)
    .execute(tx)
    .await?;
    Ok(())
}

/// The marks of the move `u` of the document `h` that are still to set on its copy: a mark
/// that is lifted on the document itself is none.
macro_rules! still_to_set {
    () => {
        "ARRAY(SELECT m FROM unnest(u.not_on_copy) m WHERE CASE m \
            WHEN 'retention-hold' THEN h.retention_hold_at IS NOT NULL \
            ELSE EXISTS (SELECT FROM restriction r \
                  WHERE r.ehr_id = u.ehr_id AND r.vo_id = u.vo_id AND r.lifted_at IS NULL \
                    AND r.follows IS NULL) END \
          ORDER BY m)"
    };
}

/// A dismissal: who said that a copy does not need which marks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dismissed {
    /// The marks.
    pub marks: Vec<String>,
    /// The operator.
    pub by: String,
    /// Who decided it, by name and role, for a record two patients could be of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// Why; absent once an erasure took it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When.
    pub at: jiff::Timestamp,
}

/// A moved document with marks somebody set after its move.
#[derive(Debug, sqlx::FromRow)]
pub struct Uncovered {
    /// The document that was moved.
    pub object: Uuid,
    /// The record it was moved from.
    pub ehr_id: EhrId,
    /// The marks still to set on the copy, by their words.
    pub marks: Vec<String>,
    /// Until when the copy is held from the patient.
    pub copy_held_until: Option<jiff_sqlx::Timestamp>,
    /// The record the copy is in.
    pub copy_ehr_id: EhrId,
    /// The version the document became there.
    pub copy_version: String,
    /// What was dismissed, oldest first.
    pub dismissed: Json<Vec<Dismissed>>,
}

/// The documents moved for the merge or the question `merge` with marks set after the move.
///
/// Those somebody dismissed are among them, and those whose copy got a hold by itself while
/// that is in force.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn uncovered(pool: &PgPool, merge: Uuid) -> Result<Vec<Uncovered>, StorageError> {
    Ok(sqlx::query_as(concat!(
        "WITH RECURSIVE gone AS ( \
            SELECT u.merge_id, u.vo_id, u.to_ehr_id, u.moved_to, 1 AS hop \
              FROM undone_merge_decision u \
             WHERE u.merge_id = $1 AND u.decision = 'move' AND u.moved_to IS NOT NULL \
               AND (u.not_on_copy <> '{}' OR u.dismissed <> '[]' OR u.copy_held_until > now()) \
            UNION ALL \
            SELECT g.merge_id, g.vo_id, u.to_ehr_id, u.moved_to, g.hop + 1 \
              FROM gone g JOIN undone_merge_decision u ON u.ehr_id = g.to_ehr_id \
               AND u.vo_id::text = split_part(g.moved_to, '::', 1) \
             WHERE u.decision = 'move' AND u.moved_to IS NOT NULL), \
         copy AS (SELECT DISTINCT ON (vo_id) merge_id, vo_id, to_ehr_id, moved_to \
           FROM gone ORDER BY vo_id, hop DESC), \
         open AS (SELECT u.vo_id, u.ehr_id, u.dismissed, c.to_ehr_id AS copy_ehr_id, \
                c.moved_to AS copy_version, \
                (SELECT max(d.withheld_until) FROM access_delay d \
                  WHERE u.copy_held_until > now() AND d.ehr_id = c.to_ehr_id \
                    AND d.vo_id::text = split_part(c.moved_to, '::', 1) \
                    AND d.released_at IS NULL \
                    AND d.withheld_until > now()) AS copy_held_until, ",
        still_to_set!(),
        " AS marks \
           FROM undone_merge_decision u JOIN copy c USING (merge_id, vo_id) \
           JOIN vo_head h ON h.vo_id = u.vo_id) \
         SELECT vo_id AS object, ehr_id, marks, copy_held_until, copy_ehr_id, copy_version, \
                dismissed \
           FROM open WHERE marks <> '{}' OR dismissed <> '[]' OR copy_held_until IS NOT NULL \
          ORDER BY vo_id"
    ))
    .bind(merge)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// How many moved documents of each merge or question have a mark still to set on their copy.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn open_on_copies(pool: &PgPool) -> Result<BTreeMap<Uuid, i64>, StorageError> {
    let open: Vec<(Uuid, i64)> = sqlx::query_as(concat!(
        "SELECT u.merge_id, count(*) FROM undone_merge_decision u \
           JOIN vo_head h ON h.vo_id = u.vo_id \
          WHERE u.not_on_copy <> '{}' AND u.decision = 'move' AND ",
        still_to_set!(),
        " <> '{}' GROUP BY u.merge_id"
    ))
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(open.into_iter().collect())
}

/// Dismisses on `tx` the `marks` the copy of the document `object` does not have, as
/// `operator` carries out because `said_by` decided it for `reason`.
///
/// It answers the record the document was moved from, and `None` when other marks are still
/// to set than `marks`, whose words are in order: somebody set one since they were read.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn dismiss(
    tx: &mut PgConnection,
    (merge, object): (Uuid, Uuid),
    marks: &[String],
    (operator, said_by, reason): (&str, Option<&str>, &str),
) -> Result<Option<EhrId>, StorageError> {
    // NOTE: PostgreSQL 19, Transaction Isolation: the statement after the lock sees the mark
    // that was set while it waited.
    sqlx::query(
        "SELECT FROM undone_merge_decision WHERE merge_id = $1 AND vo_id = $2 FOR NO KEY UPDATE",
    )
    .bind(merge)
    .bind(object)
    .execute(&mut *tx)
    .await?;
    Ok(sqlx::query_scalar(concat!(
        "UPDATE undone_merge_decision u SET not_on_copy = '{}', \
                dismissed = u.dismissed || jsonb_build_array(jsonb_strip_nulls(jsonb_build_object( \
                    'marks', $3::text[], 'by', $4::text, 'decided_by', $5::text, \
                    'reason', $6::text, 'at', now()))) \
           FROM vo_head h \
          WHERE u.merge_id = $1 AND u.vo_id = $2 AND h.vo_id = u.vo_id AND u.decision = 'move' \
            AND $3 <> '{}' AND $3 = ",
        still_to_set!(),
        " RETURNING u.ehr_id"
    ))
    .bind(merge)
    .bind(object)
    .bind(marks)
    .bind(operator)
    .bind(said_by)
    .bind(reason)
    .fetch_optional(tx)
    .await?)
}
