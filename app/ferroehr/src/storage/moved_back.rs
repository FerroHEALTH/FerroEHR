// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents that were moved out of a record and that a restore of the clinical store
//! alone brought back into it (`moved_document_back`, #8908).
//!
//! A replay notes them from the journal of withdrawals. What is noted of a document ends
//! with the next decision on it (`document_moved`), and is of no account once the document
//! is deleted. No openEHR spec governs a move or a restore: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::EhrId;
use crate::storage::error::StorageError;
use crate::storage::record_doubt::since_of;
use crate::withdrawals::access::MovedOut;

/// A document that stands again in the record it was moved out of.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Back {
    /// The record.
    pub ehr_id: EhrId,
    /// The document.
    pub vo_id: Uuid,
    /// Since when that is known.
    pub since: jiff_sqlx::Timestamp,
    /// The record it had gone to; `None` once that one is erased.
    pub to_ehr_id: Option<EhrId>,
    /// The version it was there.
    pub became: Option<String>,
}

/// What is noted of a document of one record.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Noted {
    /// The document.
    pub vo_id: Uuid,
    /// Since when it is known that it came back.
    pub since: jiff_sqlx::Timestamp,
    /// The record it had gone to; `None` once that one is erased.
    pub to_ehr_id: Option<EhrId>,
    /// The version it was there.
    pub became: Option<String>,
    /// Whether it waits for a person: it is not deleted and nobody said that it belongs there.
    pub waits: bool,
    /// What a person said of it.
    #[sqlx(json(nullable))]
    pub dismissed: Option<Dismissed>,
}

/// A person said that a document which came back belongs where it stands.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Dismissed {
    /// When.
    pub at: jiff::Timestamp,
    /// Who said so, by name and role.
    pub said_by: String,
    /// Why.
    pub reason: String,
    /// The operator.
    pub operator: String,
}

/// Those of `documents`, which the line `act` of the journal says were moved out of `ehr_id`,
/// that stand in it with no move of them and that nothing notes yet.
///
/// One a person said belongs there is among them when another line told of it then: this one
/// is of a later move.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn unnoted(
    conn: &mut PgConnection,
    (act, ehr_id): (Uuid, EhrId),
    documents: &[Uuid],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT h.vo_id FROM vo_head h \
          WHERE h.vo_id = ANY ($2) AND h.ehr_id = $1 AND h.lifecycle_state <> '523' \
            AND NOT EXISTS (SELECT FROM undone_merge_decision u \
                  WHERE u.ehr_id = $1 AND u.vo_id = h.vo_id AND u.decision = 'move') \
            AND NOT EXISTS (SELECT FROM moved_document_back b WHERE b.vo_id = h.vo_id \
                  AND (b.dismissed_at IS NULL OR b.act = $3)) \
          ORDER BY h.vo_id",
    )
    .bind(ehr_id)
    .bind(documents)
    .bind(act)
    .fetch_all(conn)
    .await?)
}

/// Notes that `documents` stand again in `ehr_id`, as the line `act` of the journal tells.
///
/// What a person said of one before its later move no longer holds.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn note(
    conn: &mut PgConnection,
    (act, ehr_id): (Uuid, EhrId),
    documents: &[&MovedOut],
) -> Result<(), StorageError> {
    let ids: Vec<Uuid> = documents.iter().map(|one| one.document).collect();
    let to: Vec<Option<Uuid>> = documents.iter().map(|one| one.to).collect();
    let became: Vec<Option<&str>> = documents.iter().map(|one| one.became.as_deref()).collect();
    sqlx::query(
        "INSERT INTO moved_document_back (vo_id, ehr_id, act, to_ehr_id, became) \
         SELECT d.vo_id, $1, $2, d.to_ehr_id, d.became \
           FROM unnest($3::uuid[], $4::uuid[], $5::text[]) AS d (vo_id, to_ehr_id, became) \
         ON CONFLICT (vo_id) DO UPDATE SET ehr_id = EXCLUDED.ehr_id, act = EXCLUDED.act, \
           to_ehr_id = EXCLUDED.to_ehr_id, became = EXCLUDED.became, since = now(), \
           dismissed_at = NULL, said_by = NULL, reason = NULL, operator = NULL",
    )
    .bind(ehr_id)
    .bind(act)
    .bind(ids)
    .bind(to)
    .bind(became)
    .execute(conn)
    .await?;
    Ok(())
}

/// The documents that stand again in the record they were moved out of and that nobody said
/// belong there, by their record.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn waiting(conn: &mut PgConnection) -> Result<Vec<Back>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT b.ehr_id, b.vo_id, b.since, b.to_ehr_id, b.became FROM moved_document_back b \
           JOIN vo_head h ON h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id \
          WHERE b.dismissed_at IS NULL AND h.lifecycle_state <> '523' \
          ORDER BY b.ehr_id, b.vo_id",
    )
    .fetch_all(conn)
    .await?)
}

/// Everything that is noted of the documents of `ehr_id`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn of_record(conn: &mut PgConnection, ehr_id: EhrId) -> Result<Vec<Noted>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT b.vo_id, b.since, b.to_ehr_id, b.became, \
                b.dismissed_at IS NULL AND h.lifecycle_state <> '523' AS waits, \
                CASE WHEN b.dismissed_at IS NOT NULL THEN jsonb_build_object('at', b.dismissed_at, \
                  'said_by', b.said_by, 'reason', b.reason, 'operator', b.operator) END AS dismissed \
           FROM moved_document_back b \
           JOIN vo_head h ON h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id \
          WHERE b.ehr_id = $1 ORDER BY b.vo_id",
    )
    .bind(ehr_id)
    .fetch_all(conn)
    .await?)
}

/// Keeps that `documents` of `ehr_id` belong there, as `said_by` said for `reason`.
///
/// `operator` carries it out. Returns those it is kept of: one that does not stand there
/// again, or of which it was said before, is not among them.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn dismiss(
    tx: &mut PgConnection,
    (ehr_id, documents): (EhrId, &[Uuid]),
    (said_by, reason, operator): (&str, &str, &str),
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "UPDATE moved_document_back b \
            SET dismissed_at = now(), said_by = $3, reason = $4, operator = $5 \
           FROM vo_head h \
          WHERE b.ehr_id = $1 AND b.vo_id = ANY ($2) AND b.dismissed_at IS NULL \
            AND h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id AND h.lifecycle_state <> '523' \
         RETURNING b.vo_id",
    )
    .bind(ehr_id)
    .bind(documents)
    .bind(said_by)
    .bind(reason)
    .bind(operator)
    .fetch_all(tx)
    .await?)
}

/// Ends the doubt about the record `ehr_id` once no document that came back waits in it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn settled(conn: &mut PgConnection, ehr_id: EhrId) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM record_doubt d WHERE d.question = $1 AND NOT EXISTS ( \
           SELECT FROM moved_document_back b \
             JOIN vo_head h ON h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id \
            WHERE b.ehr_id = $1 AND b.dismissed_at IS NULL AND h.lifecycle_state <> '523')",
    )
    .bind(ehr_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Since when the record `ehr_id` is in doubt after an import, which can have deleted the last
/// document that came back; `None` when it is not.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn still_in_doubt(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    if since_of(tx, ehr_id).await?.is_none() {
        return Ok(None);
    }
    settled(tx, ehr_id).await?;
    since_of(tx, ehr_id).await
}
