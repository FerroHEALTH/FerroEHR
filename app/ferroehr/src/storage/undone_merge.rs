// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions committed to a set of EHRs in a span of time, what a person
//! decided on their objects (#8332), and the mark on an EHR that waits for a
//! decision (#8421).
//!
//! No openEHR spec governs the review of an undone merge: our own design.

use std::collections::BTreeMap;

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::ehr_repo::UndoneMerges;
use crate::storage::error::StorageError;
use crate::storage::stored_text::StoredText;
use crate::versioning::Kind;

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
    /// The body of a `COMPOSITION` that holds one, canonical JSON, inflated when
    /// its text is asked for.
    pub body: Option<StoredText>,
    /// Whether the object has a version from before the span, or from after it.
    pub mixed: bool,
    /// The `VERSION.lifecycle_state` code.
    pub lifecycle_state: String,
    /// Whether the object stands deleted now.
    pub deleted: bool,
    /// What was decided on the object.
    pub decided: Option<Decision>,
}

/// What a person decided on an object.
#[derive(Debug, Clone)]
pub struct Decision {
    /// `leave` or `move`.
    pub kind: String,
    /// Why.
    pub reason: String,
    /// Who decided, the operator of a move out of a record in doubt.
    pub by: String,
    /// Who said whose the document is, for such a move.
    pub said_by: Option<String>,
    /// When.
    pub at: jiff_sqlx::Timestamp,
    /// Whether it was carried out.
    pub done: bool,
    /// The EHR a move goes to.
    pub to_ehr_id: Option<EhrId>,
    /// The version a moved object became.
    pub moved_to: Option<String>,
    /// The connected system that wrote it, where it was moved all the same.
    pub despite: Option<String>,
}

/// A move under way, as [`begin_move`] finds or makes it.
#[derive(Debug, Clone)]
pub struct Move {
    /// The EHR it goes to.
    pub to_ehr_id: EhrId,
    /// The version that is copied.
    pub from: String,
    /// The version it became, once it is copied.
    pub to: Option<String>,
    /// Why.
    pub reason: String,
}

/// Which versions [`written`] reads.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    /// The EHRs they were committed to.
    pub ehrs: &'a [EhrId],
    /// From when, and until when.
    pub span: (jiff_sqlx::Timestamp, jiff_sqlx::Timestamp),
    /// The kind of their objects; `None` for every kind.
    pub kind: Option<Kind>,
    /// Their objects; `None` for every one.
    pub objects: Option<&'a [Uuid]>,
    /// How many at most; `None` for each one.
    pub limit: Option<i64>,
}

/// The `wanted` versions: those of objects that wait for a decision on the merge `merge`
/// first, a deleted one after them, and then by their commit time.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn written(
    pool: &PgPool,
    merge: Uuid,
    wanted: Wanted<'_>,
) -> Result<Vec<WrittenVersion>, StorageError> {
    let (from, until) = wanted.span;
    if wanted.ehrs.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = wanted.ehrs.iter().map(|ehr| ehr.0).collect();
    let rows = sqlx::query(
        "SELECT v.ehr_id, v.kind, v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
                v.creating_system_id, v.committed_at, a.change_type, a.system_id, \
                a.committer::text AS committer, \
                CASE WHEN v.kind = 'COMPOSITION' THEN v.body END AS body, \
                EXISTS (SELECT 1 FROM version o WHERE o.vo_id = v.vo_id \
                          AND (o.committed_at < $3 OR o.committed_at >= $4)) AS mixed, \
                v.lifecycle_state, COALESCE(h.lifecycle_state = '523', false) AS deleted, \
                d.decision, d.reason, d.decided_by, d.said_by, d.decided_at, \
                d.done_at IS NOT NULL AS done, d.to_ehr_id, d.moved_to, d.despite \
         FROM version v \
         LEFT JOIN commit_audit a ON a.id = v.commit_audit_id \
         LEFT JOIN undone_merge_decision d ON d.merge_id = $1 AND d.vo_id = v.vo_id \
         LEFT JOIN vo_head h ON h.vo_id = v.vo_id \
         WHERE v.ehr_id = ANY($2) AND v.committed_at >= $3 AND v.committed_at < $4 \
           AND ($6::text IS NULL OR v.kind = $6) \
           AND ($7::uuid[] IS NULL OR v.vo_id = ANY($7)) \
         ORDER BY d.done_at IS NOT NULL OR (d.merge_id IS NULL AND h.lifecycle_state = '523'), \
                  v.committed_at, v.vo_id, v.sys_version LIMIT $5",
    )
    .bind(merge)
    .bind(&ids)
    .bind(from)
    .bind(until)
    .bind(wanted.limit)
    .bind(wanted.kind.map(Kind::as_str))
    .bind(wanted.objects)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.into_iter()
        .map(|row| {
            let kind: Option<String> = row.try_get("decision")?;
            let decided = match kind {
                Some(kind) => Some(Decision {
                    kind,
                    reason: row.try_get("reason")?,
                    by: row.try_get("decided_by")?,
                    said_by: row.try_get("said_by")?,
                    at: row.try_get("decided_at")?,
                    done: row.try_get("done")?,
                    to_ehr_id: row.try_get("to_ehr_id")?,
                    moved_to: row.try_get("moved_to")?,
                    despite: row.try_get("despite")?,
                }),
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
                mixed: row.try_get("mixed")?,
                lifecycle_state: row.try_get("lifecycle_state")?,
                deleted: row.try_get("deleted")?,
                decided,
                body: StoredText::of_row(row, "body")?,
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
        "INSERT INTO undone_merge_decision (merge_id, ehr_id, vo_id, decision, reason, decided_by, done_at) \
         VALUES ($1, $2, $3, 'leave', $4, $5, now()) ON CONFLICT DO NOTHING",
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

/// Begins on `conn` to move the object `vo_id` of `ehr_id` for the merge `merge`,
/// or takes up a move another request left half way.
///
/// It answers `None` when the object is decided on otherwise, is moved, or is being moved,
/// and when the EHR it goes to is gone. The row of that EHR is held, so an erasure of it
/// sees the move or the move sees the erasure (#8711).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn begin_move(
    conn: &mut PgConnection,
    merge: Uuid,
    (ehr_id, vo_id): (EhrId, VoId),
    (to, from, despite): (EhrId, &str, Option<&str>),
    (by, said_by, reason): (&str, Option<&str>, &str),
) -> Result<Option<Move>, StorageError> {
    let row: Option<(EhrId, String, Option<String>, String)> = sqlx::query_as(
        "INSERT INTO undone_merge_decision AS d (merge_id, ehr_id, vo_id, decision, reason, \
           decided_by, to_ehr_id, moved_from, despite, said_by, leased_until) \
         SELECT $1, $2, $3, 'move', $4, $5, e.id, $7, $8, $9, now() + interval '1 minute' \
           FROM ehr e WHERE e.id = $6 FOR KEY SHARE \
         ON CONFLICT (merge_id, vo_id) DO UPDATE SET leased_until = EXCLUDED.leased_until \
           WHERE d.decision = 'move' AND d.done_at IS NULL \
             AND (d.leased_until IS NULL OR d.leased_until < now()) \
         RETURNING d.to_ehr_id, d.moved_from, d.moved_to, d.reason",
    )
    .bind(merge)
    .bind(ehr_id)
    .bind(vo_id)
    .bind(reason)
    .bind(by)
    .bind(to)
    .bind(from)
    .bind(despite)
    .bind(said_by)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|(to_ehr_id, from, to, reason)| Move {
        to_ehr_id,
        from,
        to,
        reason,
    }))
}

/// Records on `conn` the version a moved object became, `done` once the one it
/// was copied from is deleted, and gives the lease up when it is.
///
/// It answers `false` when the EHR it went to was erased meanwhile, which settled the move.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn keep_move(
    conn: &mut PgConnection,
    (merge, vo_id): (Uuid, VoId),
    to: &str,
    done: bool,
) -> Result<bool, StorageError> {
    let kept = sqlx::query(
        "UPDATE undone_merge_decision SET moved_to = $3, \
           done_at = CASE WHEN $4 THEN now() END, \
           leased_until = CASE WHEN $4 THEN NULL ELSE leased_until END \
         WHERE merge_id = $1 AND vo_id = $2 AND decision = 'move'",
    )
    .bind(merge)
    .bind(vo_id)
    .bind(to)
    .bind(done)
    .execute(&mut *conn)
    .await?;
    Ok(kept.rows_affected() > 0)
}

/// Takes the begun move of `vo_id` back, for one that was refused and made no copy: the document
/// is undecided again, so its version of then can be moved or left.
///
/// A move that knows its copy stays.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn take_back_move(
    conn: &mut PgConnection,
    (merge, vo_id): (Uuid, VoId),
) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM undone_merge_decision WHERE merge_id = $1 AND vo_id = $2 \
            AND decision = 'move' AND moved_to IS NULL AND done_at IS NULL",
    )
    .bind(merge)
    .bind(vo_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Gives up the lease on a move that stopped, so it is taken up again at once.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn release_move(
    conn: &mut PgConnection,
    (merge, vo_id): (Uuid, VoId),
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE undone_merge_decision SET leased_until = NULL WHERE merge_id = $1 AND vo_id = $2",
    )
    .bind(merge)
    .bind(vo_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The first version of a `COMPOSITION` in `ehr_id` whose commit audit is described
/// by a text beginning with `described`, as `(vo_id, tree, creating_system_id)`.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn described_version(
    pool: &PgPool,
    ehr_id: EhrId,
    described: &str,
) -> Result<Option<(VoId, (i32, i32, i32), String)>, StorageError> {
    let row: Option<(VoId, i32, i32, i32, String)> = sqlx::query_as(
        "SELECT v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
                v.creating_system_id \
         FROM version v JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE v.ehr_id = $1 AND v.kind = 'COMPOSITION' \
           AND starts_with(a.description ->> 'value', $2) \
         ORDER BY v.committed_at, v.vo_id, v.sys_version LIMIT 1",
    )
    .bind(ehr_id)
    .bind(described)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    Ok(
        row.map(|(vo_id, trunk, number, version, system)| {
            (vo_id, (trunk, number, version), system)
        }),
    )
}

/// A deletion by its commit audit.
///
/// `Debug` shows the object and never who deleted it or why.
#[derive(Clone, sqlx::FromRow)]
pub struct DescribedDeletion {
    /// The deleted object.
    pub vo_id: VoId,
    /// The `AUDIT_DETAILS.description`.
    pub description: String,
    /// The `AUDIT_DETAILS.committer`, canonical JSON.
    pub committer: String,
    /// The `AUDIT_DETAILS.system_id`.
    pub system_id: String,
    /// When it was committed.
    pub committed_at: jiff_sqlx::Timestamp,
}

impl std::fmt::Debug for DescribedDeletion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DescribedDeletion")
            .field("vo_id", &self.vo_id)
            .field("committed_at", &self.committed_at)
            .finish_non_exhaustive()
    }
}

/// The deletion each of `objects` stands under, where its audit is described by a
/// text beginning with `described`.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn deletions_described(
    pool: &PgPool,
    objects: &[VoId],
    described: &str,
) -> Result<Vec<DescribedDeletion>, StorageError> {
    let ids: Vec<Uuid> = objects.iter().map(|object| object.0).collect();
    Ok(sqlx::query_as(
        "SELECT v.vo_id, a.description ->> 'value' AS description, \
                a.committer::text AS committer, a.system_id, v.committed_at \
         FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
             AND v.sys_version = h.trunk_head_sys_version \
         JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE h.vo_id = ANY($1) AND h.lifecycle_state = '523' \
           AND starts_with(a.description ->> 'value', $2)",
    )
    .bind(&ids)
    .bind(described)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// Marks on `conn` the rows of `ehrs` as waiting for a decision on the merge
/// `merge`, undone at `since`; one that carries the mark stays as it is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn mark(
    conn: &mut PgConnection,
    merge: Uuid,
    ehrs: &[EhrId],
    since: jiff::Timestamp,
) -> Result<(), StorageError> {
    let ids: Vec<Uuid> = ehrs.iter().map(|ehr| ehr.0).collect();
    sqlx::query(
        "UPDATE ehr SET undone_merges = COALESCE(undone_merges, '{}') || $2 \
         WHERE id = ANY($1) AND (undone_merges IS NULL OR NOT undone_merges @> $2)",
    )
    .bind(ids)
    .bind(Json(UndoneMerges::from([(merge, since)])))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Takes the marks of `merges` off every EHR on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn unmark(conn: &mut PgConnection, merges: &[Uuid]) -> Result<(), StorageError> {
    let merges: Vec<String> = merges.iter().map(Uuid::to_string).collect();
    sqlx::query(
        "UPDATE ehr SET undone_merges = NULLIF(undone_merges - $1::text[], '{}') \
         WHERE undone_merges IS NOT NULL AND undone_merges ?| $1::text[]",
    )
    .bind(merges)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The merges any EHR is marked with, read on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn marked(conn: &mut PgConnection) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT m.id::uuid FROM ehr e \
         CROSS JOIN LATERAL jsonb_object_keys(e.undone_merges) AS m (id) \
         WHERE e.undone_merges IS NOT NULL",
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// The EHR each of `objects` stands in, but for the deleted ones.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn holders(
    pool: &PgPool,
    objects: &[VoId],
) -> Result<BTreeMap<Uuid, EhrId>, StorageError> {
    if objects.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids: Vec<Uuid> = objects.iter().map(|object| object.0).collect();
    let rows: Vec<(Uuid, EhrId)> = sqlx::query_as(
        "SELECT vo_id, ehr_id FROM vo_head \
         WHERE vo_id = ANY($1) AND ehr_id IS NOT NULL AND lifecycle_state <> '523'",
    )
    .bind(&ids)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(rows.into_iter().collect())
}
