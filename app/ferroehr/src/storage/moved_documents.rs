// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents that a move after an undone merge brought from one EHR into another, for
//! the erasure of the EHR they went to.
//!
//! It takes their content out of every record they
//! passed (GDPR Art. 17, #8711). No openEHR spec governs a move or a physical deletion: our
//! own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::withdrawals::access::MovedOn;

/// What of a moved document stands in the record it was moved from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Stands {
    /// It stands there with nothing later of another's, so all of it goes.
    Whole,
    /// Its move stopped before the deletion, so the change feed was told of no move, and a
    /// later version stays.
    Stopped,
    /// It ended there.
    Ended,
}

/// A document that was moved out of a record, or was to be, as it is there when the content
/// it was moved for is erased.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Moved {
    /// The EHR it was moved from.
    pub ehr_id: EhrId,
    /// The document.
    pub vo_id: VoId,
    /// What of it stands there.
    pub stands: Stands,
    /// Whether its processing or that of its EHR is restricted (GDPR Art. 18).
    pub restricted: bool,
    /// `EHR_STATUS.is_modifiable` of that EHR.
    pub is_modifiable: bool,
}

/// How the audit of the deletion that ends a move begins; the version the document became
/// follows, then a full stop and the reason.
pub const MOVED_TO: &str = "Moved after an undone merge to ";

/// Reads each [`Moved`] of the `vo_head` `h` that `$from` names, where `$ours` holds for the
/// decision `u` of a move the erasure is about. `$2` is [`MOVED_TO`].
///
/// A deletion later than the version that was moved ends what the move was to bring, and so
/// does a later version that another move which has not ended is to bring elsewhere. A move
/// stopped when it has not ended and made no deletion, whoever deleted the document since.
macro_rules! moved {
    ($ours:literal, $from:literal) => {
        concat!(
            "SELECT e.id AS ehr_id, h.vo_id, CASE WHEN h.lifecycle_state = '523' THEN 'ended' \
                WHEN COALESCE(w.theirs <= w.ours, w.theirs IS NULL) AND NOT EXISTS ( \
                    SELECT 1 FROM version d WHERE d.tier = h.tier AND d.vo_id = h.vo_id \
                       AND d.lifecycle_state = '523' AND d.sys_version > w.ours) THEN 'whole' \
                WHEN COALESCE(w.open, true) THEN 'stopped' ELSE 'ended' END AS stands, \
                COALESCE(h.restricted_at, e.restricted_at) IS NOT NULL AS restricted, \
                e.is_modifiable FROM ",
            $from,
            " JOIN ehr e ON e.id = h.ehr_id CROSS JOIN LATERAL ( \
                SELECT max(f.sys_version) FILTER (WHERE ",
            $ours,
            ") AS ours, \
                       max(f.sys_version) FILTER (WHERE u.done_at IS NULL AND NOT (",
            $ours,
            ")) AS theirs, \
                       bool_or(u.done_at IS NULL AND NOT EXISTS ( \
                           SELECT 1 FROM version d JOIN commit_audit a ON a.id = d.commit_audit_id \
                            WHERE d.tier = h.tier AND d.vo_id = h.vo_id \
                              AND d.lifecycle_state = '523' AND d.sys_version > f.sys_version \
                              AND starts_with(a.description ->> 'value', \
                                              $2 || u.moved_to || '.'))) \
                           FILTER (WHERE ",
            $ours,
            ") AS open \
                  FROM undone_merge_decision u JOIN version f \
                    ON f.tier = h.tier AND f.vo_id = h.vo_id \
                   AND f.vo_id::text || '::' || f.creating_system_id || '::' \
                       || f.trunk_version::text || CASE WHEN f.branch_number = 0 THEN '' \
                          ELSE '.' || f.branch_number::text || '.' || f.branch_version::text \
                          END = u.moved_from \
                 WHERE u.ehr_id = h.ehr_id AND u.vo_id = h.vo_id AND u.decision = 'move') w "
        )
    };
}

/// Locks the rows of `ehr_ids`, and of the EHRs a document was moved into them from,
/// until the erasure ends, in one order, and answers those documents (`moved_into`).
///
/// A document of an EHR that is erased itself is not among them (#8693, #8711).
///
/// Every CONTRIBUTION holds the row of its EHR until it is committed
/// (PostgreSQL, "Row-Level Locks": a foreign key takes `FOR KEY SHARE`), so a commit
/// under way ends first and the statements after this one see what it wrote. A move into an
/// EHR holds its row the same way, so once the rows are locked none begins, and the
/// documents are read after that. `None` is of a statement that saw no move at all, and
/// [`delete_ehrs`] says whether one ended while it waited.
///
/// [`delete_ehrs`]: crate::storage::erasure::delete_ehrs
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn lock_ehrs(
    tx: &mut PgConnection,
    ehr_ids: &[EhrId],
) -> Result<Option<Vec<Moved>>, StorageError> {
    let locked = lock(&mut *tx, ehr_ids).await?;
    if locked.is_empty() {
        return Ok(None);
    }
    let moved = moved_into(&mut *tx, ehr_ids).await?;
    if moved.iter().all(|one| locked.contains(&one.ehr_id)) {
        return Ok(Some(moved));
    }
    // One ended while the first statement waited, and its EHR is not held yet.
    lock(&mut *tx, ehr_ids).await?;
    moved_into(tx, ehr_ids).await.map(Some)
}

/// Locks `ehr_ids` and the EHRs a document was moved into them from, and answers the latter.
async fn lock(tx: &mut PgConnection, ehr_ids: &[EhrId]) -> Result<Vec<EhrId>, StorageError> {
    let locked: Vec<Option<EhrId>> = sqlx::query_scalar(
        "SELECT CASE WHEN id <> ALL($1) THEN id END FROM ehr WHERE id = ANY(ARRAY(SELECT unnest($1::uuid[]) UNION \
           SELECT m.ehr_id FROM moved_into($1) m)) \
         ORDER BY id FOR UPDATE",
    )
    .bind(ehr_ids)
    .fetch_all(&mut *tx)
    .await?;
    Ok(locked.into_iter().flatten().collect())
}

/// The documents that were moved into `ehr_ids` out of another EHR, over every record they
/// passed, or that a move which stopped was to bring there.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
async fn moved_into(
    conn: &mut PgConnection,
    ehr_ids: &[EhrId],
) -> Result<Vec<Moved>, StorageError> {
    Ok(sqlx::query_as(concat!(
        moved!(
            "u.merge_id = ANY(i.merges)",
            "(SELECT m.vo_id, array_agg(m.merge_id) AS merges FROM moved_into($1) m \
               WHERE m.ehr_id <> ALL($1) GROUP BY m.vo_id) i JOIN vo_head h ON h.vo_id = i.vo_id"
        ),
        "ORDER BY h.vo_id"
    ))
    .bind(ehr_ids)
    .bind(MOVED_TO)
    .fetch_all(conn)
    .await?)
}

/// Locks the EHR that holds the document `vo_id` until the erasure of its content ends;
/// `None` when no EHR holds it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn lock_document(
    tx: &mut PgConnection,
    vo_id: VoId,
) -> Result<Option<Moved>, StorageError> {
    sqlx::query(
        "SELECT FROM ehr WHERE id = (SELECT ehr_id FROM vo_head WHERE vo_id = $1) FOR UPDATE",
    )
    .bind(vo_id)
    .execute(&mut *tx)
    .await?;
    Ok(
        sqlx::query_as(concat!(moved!("true", "vo_head h"), "WHERE h.vo_id = $1"))
            .bind(vo_id)
            .bind(MOVED_TO)
            .fetch_optional(tx)
            .await?,
    )
}

/// Whether the content of the document `vo_id` was erased with the EHR it was moved to, and
/// no version up to the one that was moved has any; `None` when no EHR holds the document.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn document_emptied(
    conn: &mut PgConnection,
    vo_id: VoId,
) -> Result<Option<bool>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM undone_merge_decision u JOIN version m \
                ON m.tier = h.tier AND m.vo_id = h.vo_id \
               AND m.vo_id::text || '::' || m.creating_system_id || '::' || m.trunk_version::text \
                   || CASE WHEN m.branch_number = 0 THEN '' \
                      ELSE '.' || m.branch_number::text || '.' || m.branch_version::text END \
                   = u.moved_from \
             WHERE u.ehr_id = h.ehr_id AND u.vo_id = h.vo_id AND u.decision = 'leave' \
               AND NOT EXISTS (SELECT 1 FROM version v WHERE v.tier = h.tier \
                    AND v.vo_id = h.vo_id AND v.sys_version <= m.sys_version \
                    AND v.lifecycle_state <> '523')) \
           FROM vo_head h WHERE h.vo_id = $1",
    )
    .bind(vo_id)
    .fetch_optional(conn)
    .await?)
}

/// Records that the document `vo_id` of `ehr_id` went on as `moved` says, the version `from`
/// of it: an erasure of that EHR leaves it alone then and names where it went.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn went_on(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    moved: &MovedOn,
    from: &str,
) -> Result<(), StorageError> {
    sqlx::query(
        "WITH begun AS (UPDATE undone_merge_decision \
            SET to_ehr_id = $3, moved_to = $4, done_at = COALESCE(done_at, now()), \
                leased_until = NULL \
          WHERE ehr_id = $1 AND vo_id = $2 AND decision = 'move' RETURNING vo_id) \
         INSERT INTO undone_merge_decision (merge_id, ehr_id, vo_id, decision, reason, \
                decided_by, done_at, to_ehr_id, moved_from, moved_to) \
         SELECT '00000000-0000-0000-0000-000000000000', $1, $2, 'move', '', \
                'the replay after a restore', now(), $3, $5, $4 \
          WHERE NOT EXISTS (SELECT 1 FROM begun)",
    )
    .bind(ehr_id)
    .bind(moved.document)
    .bind(moved.to)
    .bind(&moved.became)
    .bind(from)
    .execute(conn)
    .await?;
    Ok(())
}

/// The documents that stand in `ehr_id` and may be another person's by now.
///
/// It is asked where a line says that the EHR was erased and not what had moved on from it.
/// `None` where nothing says that one may be, and an empty list where it cannot be named.
/// It is one that a move brought there or was to take away, any where an undone merge
/// waits for a decision.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn may_have_moved_on(
    conn: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<Vec<Uuid>>, StorageError> {
    let (documents, waits): (Vec<Uuid>, bool) = sqlx::query_as(
        "SELECT ARRAY(SELECT h.vo_id FROM vo_head h \
                  WHERE h.ehr_id = $1 AND h.lifecycle_state <> '523' AND EXISTS ( \
                        SELECT 1 FROM undone_merge_decision u WHERE u.decision = 'move' \
                           AND ((u.to_ehr_id = $1 \
                                 AND split_part(u.moved_to, '::', 1) = h.vo_id::text) \
                             OR (u.ehr_id = $1 AND u.vo_id = h.vo_id AND u.done_at IS NULL))) \
                  ORDER BY h.vo_id), \
                EXISTS (SELECT 1 FROM ehr e WHERE e.id = $1 AND e.undone_merges IS NOT NULL)",
    )
    .bind(ehr_id)
    .fetch_one(conn)
    .await?;
    Ok((waits || !documents.is_empty()).then_some(documents))
}

/// Whether the patient `subject` names, as `(namespace, id)`, is one of a merge that stands,
/// read on the party domain. Once it is undone, a document in their EHR may be the other's.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn stands_merged(
    conn: &mut PgConnection,
    (namespace, id): (&str, &str),
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pmir_merge m WHERE m.reverted_by IS NULL \
            AND (m.merged_person::text = $2 OR m.survivor_person::text = $2 \
              OR m.subjects @> jsonb_build_array(jsonb_build_array($1::text, $2::text)) \
              OR m.survivor_subjects \
                 @> jsonb_build_array(jsonb_build_array($1::text, $2::text))))",
    )
    .bind(namespace)
    .bind(id)
    .fetch_one(conn)
    .await?)
}

/// Takes every version of `standing`, documents whose move stopped before their deletion,
/// for what the move was to bring: one that was committed since is of the same document.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn whole_documents(tx: &mut PgConnection, standing: &[VoId]) -> Result<(), StorageError> {
    if standing.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE undone_merge_decision u \
            SET moved_from = v.vo_id::text || '::' || v.creating_system_id || '::' \
                || v.trunk_version::text || CASE WHEN v.branch_number = 0 THEN '' \
                   ELSE '.' || v.branch_number::text || '.' || v.branch_version::text END \
           FROM vo_head h JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                AND v.sys_version = h.head_sys_version \
          WHERE u.vo_id = ANY($1) AND u.vo_id = h.vo_id AND u.decision = 'move'",
    )
    .bind(standing)
    .execute(tx)
    .await?;
    Ok(())
}

/// Erases the content of the document `moved` in the record it was moved from, as the
/// erasure of the EHR it went to does (`moved_document_erased`).
///
/// A backup or an archive from before the move knows of none, and the row of an erasure
/// before has nothing to settle any more. So a row that says so is written first, under the
/// nil id: no merge of the party domain has it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn empty_document(tx: &mut PgConnection, moved: &Moved) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO undone_merge_decision (merge_id, ehr_id, vo_id, decision, reason, \
                decided_by, to_ehr_id, moved_from) \
         SELECT '00000000-0000-0000-0000-000000000000', $1, $2, 'move', \
                'erased with the EHR it was moved to', 'the replay after a restore', $1, \
                v.vo_id::text || '::' || v.creating_system_id || '::' || v.trunk_version::text \
                || CASE WHEN v.branch_number = 0 THEN '' \
                   ELSE '.' || v.branch_number::text || '.' || v.branch_version::text END \
           FROM version v WHERE v.vo_id = $2 \
            AND NOT EXISTS (SELECT 1 FROM undone_merge_decision u \
                             WHERE u.ehr_id = $1 AND u.vo_id = $2 AND u.decision = 'move') \
          ORDER BY v.lifecycle_state = '523', v.sys_version DESC LIMIT 1 \
         ON CONFLICT (merge_id, vo_id) DO UPDATE SET decision = 'move', done_at = NULL, \
                ehr_id = EXCLUDED.ehr_id, to_ehr_id = EXCLUDED.to_ehr_id, \
                moved_from = EXCLUDED.moved_from",
    )
    .bind(moved.ehr_id)
    .bind(moved.vo_id)
    .execute(&mut *tx)
    .await?;
    if moved.stands == Stands::Whole {
        whole_documents(&mut *tx, &[moved.vo_id]).await?;
    }
    sqlx::query(
        "UPDATE undone_merge_decision SET decision = 'leave', \
                done_at = COALESCE(done_at, now()), to_ehr_id = NULL, moved_to = NULL, \
                leased_until = NULL, reason = '', \
                dismissed = (SELECT coalesce(jsonb_agg(d.one - 'reason'), '[]') \
                               FROM jsonb_array_elements(dismissed) AS d (one)) \
          WHERE ehr_id = $1 AND vo_id = $2 AND decision = 'move'",
    )
    .bind(moved.ehr_id)
    .bind(moved.vo_id)
    .execute(tx)
    .await?;
    Ok(())
}
