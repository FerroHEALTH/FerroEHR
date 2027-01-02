// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records a pseudonym in question concerns, by their subject reference (#8840).
//!
//! The question is the party domain's; what is held here says only which records it
//! touches, so whoever opens or writes one is told without a second store. No openEHR
//! spec governs it: our own design.

use std::collections::BTreeSet;

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::marks::refresh_restriction_marks;
use crate::versioning::Kind;

/// What a record is to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    /// Of a patient the one in doubt can be of, of one of two patients with one number, or
    /// of one whose documents under another record wait for an administrator.
    Own,
    /// In doubt, and still announced for its patient, who keeps it until the answer.
    Kept,
    /// It opens for no patient: in doubt, or its answer is not worked in yet.
    Closed,
    /// Nobody can tell any more which of the patients it is of.
    Nobody,
    /// In doubt no longer: the answer named its patient.
    Answered,
    /// Another one of the patient the answer named, or who keeps the one in doubt.
    Holder,
}

impl Standing {
    const fn code(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Kept => "kept",
            Self::Closed => "closed",
            Self::Nobody => "nobody",
            Self::Answered => "answered",
            Self::Holder => "holder",
        }
    }
}

/// One record a question concerns.
///
/// `Debug` leaves the subject reference out.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Doubt {
    /// The question.
    pub question: Uuid,
    /// The namespace of the record's subject reference.
    pub namespace: String,
    /// Its value, in lower case.
    pub value: String,
    /// What the record is to the question.
    pub standing: Standing,
    /// Since when the question stands or is answered.
    pub since: jiff::Timestamp,
}

impl std::fmt::Debug for Doubt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Doubt")
            .field("question", &self.question)
            .field("standing", &self.standing)
            .field("since", &self.since)
            .finish_non_exhaustive()
    }
}

/// The subject references of `references` an EHR names, each as it was asked.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn with_a_record(
    conn: &mut PgConnection,
    references: &[(String, String)],
) -> Result<BTreeSet<(String, String)>, StorageError> {
    let (namespaces, values): (Vec<&str>, Vec<&str>) = references
        .iter()
        .map(|(namespace, value)| (namespace.as_str(), value.as_str()))
        .unzip();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.namespace, a.value FROM unnest($1::text[], $2::text[]) AS a (namespace, value) \
         WHERE EXISTS (SELECT FROM ehr e WHERE e.subject_namespace = a.namespace \
           AND e.subject_id IN (a.value, lower(a.value), upper(a.value)))",
    )
    .bind(namespaces)
    .bind(values)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The subject references of `references` whose EHR holds a `COMPOSITION` that is not deleted
/// and was first written before the time of `before` at the same place.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn with_a_document_before(
    conn: &mut PgConnection,
    references: &[(String, String)],
    before: &[jiff_sqlx::Timestamp],
) -> Result<BTreeSet<(String, String)>, StorageError> {
    let (namespaces, values): (Vec<&str>, Vec<&str>) = references
        .iter()
        .map(|(namespace, value)| (namespace.as_str(), value.as_str()))
        .unzip();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.namespace, a.value \
           FROM unnest($1::text[], $2::text[], $3::timestamptz[]) AS a (namespace, value, before) \
         WHERE EXISTS (SELECT FROM ehr e \
           JOIN vo_head h ON h.ehr_id = e.id AND h.kind = $4 AND h.lifecycle_state <> '523' \
           JOIN version v ON v.vo_id = h.vo_id AND v.committed_at < a.before \
          WHERE e.subject_namespace = a.namespace \
            AND e.subject_id IN (a.value, lower(a.value), upper(a.value)))",
    )
    .bind(namespaces)
    .bind(values)
    .bind(before)
    .bind(Kind::Composition.as_str())
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Makes the rows those of `doubts`, and one for each record a moved document stands in again
/// after a restore (`moved_back`, #8908), which stays with its patient. Returns the
/// subjects of the latter.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn replace(
    tx: &mut PgConnection,
    doubts: &BTreeSet<Doubt>,
) -> Result<BTreeSet<(String, String)>, StorageError> {
    let questions: Vec<Uuid> = doubts.iter().map(|one| one.question).collect();
    let namespaces: Vec<&str> = doubts.iter().map(|one| one.namespace.as_str()).collect();
    let values: Vec<&str> = doubts.iter().map(|one| one.value.as_str()).collect();
    let standings: Vec<&str> = doubts.iter().map(|one| one.standing.code()).collect();
    let since: Vec<jiff_sqlx::Timestamp> = doubts
        .iter()
        .map(|one| jiff_sqlx::Timestamp::from(one.since))
        .collect();
    let back: Vec<(String, String)> = sqlx::query_as(
        "WITH back AS MATERIALIZED (SELECT e.id, e.subject_namespace, lower(e.subject_id) AS value, \
                min(b.since) AS since \
             FROM moved_document_back b \
             JOIN vo_head h ON h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id \
                  AND h.lifecycle_state <> '523' \
             JOIN ehr e ON e.id = b.ehr_id \
            WHERE b.dismissed_at IS NULL AND e.subject_id IS NOT NULL \
              AND e.subject_namespace IS NOT NULL GROUP BY e.id), \
           wanted AS (SELECT * FROM unnest($1::uuid[], $2::text[], $3::text[], $4::text[], \
                $5::timestamptz[]) AS w (question, namespace, value, standing, since) \
             UNION ALL SELECT id, subject_namespace, value, 'kept', since FROM back), \
           gone AS (DELETE FROM record_doubt d WHERE NOT EXISTS (SELECT FROM wanted w \
                WHERE w.question = d.question AND w.namespace = d.namespace AND w.value = d.value)), \
           written AS (INSERT INTO record_doubt AS d (question, namespace, value, standing, since) \
         SELECT question, namespace, value, standing, since FROM wanted \
         ON CONFLICT (question, namespace, value) DO UPDATE \
           SET standing = EXCLUDED.standing, since = EXCLUDED.since, told_at = now() \
           WHERE (d.standing, d.since) IS DISTINCT FROM (EXCLUDED.standing, EXCLUDED.since)) \
         SELECT subject_namespace, value FROM back",
    )
    .bind(questions)
    .bind(namespaces)
    .bind(values)
    .bind(standings)
    .bind(since)
    .fetch_all(&mut *tx)
    .await?;
    Ok(back.into_iter().collect())
}

/// Since when a record of the patient `(namespace, value)` names is in doubt; `None`
/// when none is.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn since(
    pool: &PgPool,
    namespace: &str,
    value: &str,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    let since: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(
        "SELECT min(since) FROM record_doubt \
         WHERE namespace = $1 AND value = lower($2) AND standing IN ('own', 'kept', 'closed', 'nobody')",
    )
    .bind(namespace)
    .bind(value)
    .fetch_one(&mut *acquire(pool).await?)
    .await?;
    Ok(since.map(jiff_sqlx::Timestamp::to_jiff))
}

/// Since when the record `ehr_id`, or one of its patient, is in doubt; `None` when none is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn since_of(
    conn: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    let since: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(
        "SELECT min(d.since) FROM ehr e JOIN record_doubt d ON d.value = lower(e.subject_id) \
           AND d.namespace = e.subject_namespace \
         WHERE e.id = $1 AND d.standing IN ('own', 'kept', 'closed', 'nobody')",
    )
    .bind(ehr_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(since.map(jiff_sqlx::Timestamp::to_jiff))
}

/// The records in doubt that stay with their patient while a restriction of the whole
/// EHR of another one they can be of is in force, by their subject reference.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn beside_a_restriction(
    conn: &mut PgConnection,
) -> Result<BTreeSet<(String, String)>, StorageError> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT d.namespace, d.value FROM record_doubt d \
           JOIN record_doubt o ON o.question = d.question AND o.standing = 'own' \
           JOIN ehr p ON p.subject_namespace = o.namespace \
                     AND p.subject_id IN (o.value, upper(o.value)) \
           JOIN restriction r ON r.ehr_id = p.id AND r.vo_id IS NULL AND r.lifted_at IS NULL \
          WHERE d.standing = 'kept'",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The id of the register row of a document that follows the restriction `r` of the patient
/// `m` moved it to, the same each time.
macro_rules! followed_document {
    () => {
        "encode(substring(sha256(convert_to(concat_ws('/', r.id, m.vo_id), 'UTF8')) FOR 16), 'hex')::uuid"
    };
}

/// A restriction a record, or one document of it, has to get because a patient it can be
/// of, or turned out to be of, has one.
#[derive(Debug, sqlx::FromRow)]
pub struct Follows {
    /// The id its register row gets, the same each time it is computed.
    pub id: Uuid,
    /// The record.
    pub ehr_id: EhrId,
    /// The one document of it that is that patient's; `None` for the record as a whole.
    pub vo_id: Option<VoId>,
    /// The ground of the restriction it follows.
    pub ground: String,
    /// The register row it follows.
    pub source: Uuid,
}

/// The restrictions of a whole EHR that a record has to follow and does not have yet.
///
/// They are those of each patient it can be of while it is at none, and those its patient
/// had when the answer named them. A document that was moved out of a record in doubt to a
/// restricted patient follows theirs in every record it passed, where its earlier versions
/// are, also one asked for after the move.
///
/// One an operator lifted after the answer stays lifted.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn restrictions_to_follow(conn: &mut PgConnection) -> Result<Vec<Follows>, StorageError> {
    Ok(sqlx::query_as(concat!(
        "(SELECT w.id, w.ehr_id, NULL::uuid AS vo_id, w.ground, w.source FROM (SELECT DISTINCT encode(substring(sha256(convert_to(concat_ws('/', r.id, x.id, \
                    extract(epoch FROM d.since)), 'UTF8')) FOR 16), 'hex')::uuid AS id, \
                x.id AS ehr_id, r.ground, r.id AS source, d.told_at, d.standing = 'answered' AS answered \
           FROM record_doubt d \
           JOIN record_doubt o ON o.question = d.question \
                AND (d.standing, o.standing) IN (('closed', 'own'), ('nobody', 'own'), ('answered', 'holder')) \
           JOIN ehr p ON p.subject_namespace = o.namespace \
                     AND p.subject_id IN (o.value, upper(o.value)) \
           JOIN restriction r ON r.ehr_id = p.id AND r.vo_id IS NULL AND r.lifted_at IS NULL \
                AND (d.standing <> 'answered' OR r.requested_at <= d.told_at) \
           JOIN ehr x ON x.subject_namespace = d.namespace \
                     AND x.subject_id IN (d.value, upper(d.value)) AND x.id <> p.id) w \
         WHERE NOT EXISTS (SELECT FROM restriction h \
                 WHERE h.ehr_id = w.ehr_id AND h.follows = w.source AND h.vo_id IS NULL \
                   AND (h.lifted_at IS NULL OR (w.answered AND h.lifted_at >= w.told_at)))) \
         UNION ALL \
         (SELECT ",
        followed_document!(),
        ", m.ehr_id, m.vo_id, r.ground, r.id FROM restriction r \
           CROSS JOIN LATERAL moved_into(ARRAY[r.ehr_id]) m \
           JOIN undone_merge_decision u ON u.merge_id = m.merge_id AND u.vo_id = m.vo_id \
          WHERE r.vo_id IS NULL AND r.lifted_at IS NULL \
            AND EXISTS (SELECT FROM undone_merge_decision t \
                  WHERE t.to_ehr_id = r.ehr_id AND t.said_by IS NOT NULL) \
            AND u.said_by IS NOT NULL AND u.done_at IS NOT NULL AND m.ehr_id <> r.ehr_id \
            AND NOT EXISTS (SELECT FROM restriction h \
                  WHERE h.ehr_id = m.ehr_id AND h.vo_id = m.vo_id AND h.follows = r.id \
                    AND h.lifted_at IS NULL)) \
         ORDER BY 2, 1"
    ))
    .fetch_all(&mut *conn)
    .await?)
}

/// Each record with a restriction that follows one that is lifted, or one of a patient the
/// record is not and can no longer be of: the register rows that end.
///
/// The time they end at is of the clock `told_at` is read from.
///
/// That of a document moved to a restricted patient ends with theirs, or with its way back.
///
/// A patient deleted at the Registry has no `PERSON` there any more, so a record that is at
/// none, or whose patient is not known, keeps what it follows.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn restrictions_that_end(
    conn: &mut PgConnection,
) -> Result<Vec<(EhrId, Vec<Uuid>, jiff_sqlx::Timestamp)>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT f.ehr_id, array_agg(f.id), now() FROM restriction f \
         WHERE f.follows IS NOT NULL AND f.lifted_at IS NULL \
           AND NOT (f.vo_id IS NOT NULL AND EXISTS (SELECT FROM restriction r \
                 WHERE r.id = f.follows AND r.lifted_at IS NULL)) \
           AND NOT EXISTS (SELECT FROM restriction r \
                 JOIN ehr p ON p.id = r.ehr_id JOIN ehr x ON x.id = f.ehr_id \
                 JOIN record_doubt d ON d.namespace = x.subject_namespace \
                      AND d.value = lower(x.subject_id) \
                WHERE r.id = f.follows AND r.lifted_at IS NULL AND f.vo_id IS NULL \
                  AND (d.standing IN ('closed', 'nobody') OR (d.standing = 'answered' AND COALESCE( \
                       (SELECT bool_or(o.namespace = p.subject_namespace \
                                       AND o.value = lower(p.subject_id)) \
                          FROM record_doubt o \
                         WHERE o.question = d.question AND o.standing = 'holder'), true)))) \
         GROUP BY f.ehr_id ORDER BY f.ehr_id",
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// Writes `one` into the register and the marks it implies.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn follow(tx: &mut PgConnection, one: &Follows) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO restriction (id, ehr_id, vo_id, ground, note, follows) \
         VALUES ($1, $2, $5, $3, CASE WHEN $5::uuid IS NULL \
             THEN 'a patient this record can be of is restricted' \
             ELSE 'the document is moved to a patient who is restricted' END, $4) \
         ON CONFLICT (id) DO UPDATE SET lifted_at = NULL, follows = EXCLUDED.follows",
    )
    .bind(one.id)
    .bind(one.ehr_id)
    .bind(&one.ground)
    .bind(one.source)
    .bind(one.vo_id)
    .execute(&mut *tx)
    .await?;
    refresh_restriction_marks(tx, one.ehr_id).await
}

/// Puts the retention hold of the object `from`, when it has one, on `to` as well, with its
/// time: a copy of what is held is held.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn carry_retention_hold(
    tx: &mut PgConnection,
    from: VoId,
    to: VoId,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE vo_head c SET retention_hold_at = h.retention_hold_at FROM vo_head h \
          WHERE c.vo_id = $2 AND h.vo_id = $1 AND h.retention_hold_at IS NOT NULL",
    )
    .bind(from)
    .bind(to)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Restricts the document `vo_id` of `ehr_id` for as long as the EHR `to` it is moved to is
/// restricted as a whole.
///
/// Its earlier versions stay where they were; [`restrictions_to_follow`] has the records it
/// passed before. The marks are the caller's to refresh.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn keep_restricted(
    tx: &mut PgConnection,
    (ehr_id, vo_id): (EhrId, VoId),
    to: EhrId,
) -> Result<(), StorageError> {
    sqlx::query(concat!(
        "INSERT INTO restriction (id, ehr_id, vo_id, ground, note, follows) \
         SELECT ",
        followed_document!(),
        ", $1, m.vo_id, r.ground, 'the document is moved to a patient who is restricted', r.id \
           FROM restriction r CROSS JOIN (SELECT $2::uuid AS vo_id) m \
          WHERE r.ehr_id = $3 AND r.vo_id IS NULL AND r.lifted_at IS NULL \
         ON CONFLICT (id) DO UPDATE SET lifted_at = NULL"
    ))
    .bind(ehr_id)
    .bind(vo_id)
    .bind(to)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Ends the restriction the document `vo_id` of `ehr_id` had because of the patient it was
/// moved to, once it is moved back: its earlier versions are not that patient's. The marks
/// are the caller's to refresh.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn release(
    tx: &mut PgConnection,
    (ehr_id, vo_id): (EhrId, VoId),
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE restriction SET lifted_at = now() \
          WHERE ehr_id = $1 AND vo_id = $2 AND follows IS NOT NULL AND lifted_at IS NULL",
    )
    .bind(ehr_id)
    .bind(vo_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// How many documents stand in the record `ehr_id`: each `COMPOSITION` that is not deleted.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn standing_documents(pool: &PgPool, ehr_id: EhrId) -> Result<i64, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM vo_head \
          WHERE ehr_id = $1 AND kind = $2 AND lifecycle_state <> '523'",
    )
    .bind(ehr_id)
    .bind(Kind::Composition.as_str())
    .fetch_one(&mut *acquire(pool).await?)
    .await?)
}

/// One document that was moved out of a record in doubt, or back into it.
#[derive(Debug, sqlx::FromRow)]
pub struct Sorted {
    /// Whether it came back.
    pub back: bool,
    /// The document as the record in doubt names it.
    pub object: Option<String>,
    /// The other record; `None` once that is erased.
    pub other: Option<EhrId>,
    /// Who said whose it is, by name and role.
    pub said_by: String,
    /// Why; empty once the patient it went to is erased.
    pub reason: String,
    /// The operator.
    pub operator: String,
    /// When.
    pub at: jiff_sqlx::Timestamp,
}

/// The moves out of the record `ehr_id` and back into it for `question`, the newest first
/// and at most `limit`.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn moves_of(
    pool: &PgPool,
    (question, ehr_id): (Uuid, EhrId),
    limit: i64,
) -> Result<Vec<Sorted>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT u.ehr_id <> $2 AS back, u.said_by, u.reason, u.decided_by AS operator, \
                u.decided_at AS at, o.id AS other, \
                CASE WHEN u.ehr_id = $2 THEN u.vo_id::text \
                     ELSE split_part(u.moved_to, '::', 1) END AS object \
           FROM undone_merge_decision u \
           LEFT JOIN ehr o ON o.id = CASE WHEN u.ehr_id = $2 THEN u.to_ehr_id ELSE u.ehr_id END \
          WHERE u.merge_id = $1 AND u.said_by IS NOT NULL AND u.done_at IS NOT NULL \
            AND (u.ehr_id = $2 OR u.to_ehr_id = $2) \
          ORDER BY u.decided_at DESC, u.vo_id LIMIT $3",
    )
    .bind(question)
    .bind(ehr_id)
    .bind(limit)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}
