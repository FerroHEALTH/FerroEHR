// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The head rows that name no root archetype although their version has content,
//! and the statement that fills them from the root nodes. No openEHR spec
//! governs the head row: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::import::lock_containers;
use crate::ids::VoId;
use crate::storage::error::StorageError;

/// At most `limit` objects after `after`, in id order, whose head row names no
/// root archetype and is not logically deleted.
///
/// `idx_vo_head_no_archetype` holds the heads without a root archetype alone, so
/// the read passes over the deleted objects and reads no other head.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub(crate) async fn without_archetype(
    conn: &mut PgConnection,
    after: VoId,
    limit: i64,
) -> Result<Vec<VoId>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT vo_id FROM vo_head \
         WHERE root_archetype IS NULL AND lifecycle_state <> '523' AND vo_id > $1 \
         ORDER BY vo_id LIMIT $2",
    )
    .bind(after)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?)
}

/// Writes to the head row of each of `objects` that names no root archetype the
/// one of the root node of the version it names; returns how many it wrote.
///
/// The objects are locked as a commit locks them ([`lock_containers`]).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub(crate) async fn fill_archetype(
    tx: &mut PgConnection,
    objects: &[VoId],
) -> Result<u64, StorageError> {
    lock_containers(&mut *tx, objects.iter().copied()).await?;
    let ids: Vec<Uuid> = objects.iter().map(|object| object.0).collect();
    Ok(sqlx::query(
        "UPDATE vo_head h SET root_archetype = r.archetype \
         FROM (SELECT b.vo_id, b.trunk_head_content_key, \
                      COALESCE(n.data ->> 'archetype_node_id', \
                               ext.node_archetype_node_id(n.archetype, n.rm_version)) AS archetype \
               FROM vo_head b JOIN node n ON n.tier = b.tier AND n.vo_id = b.vo_id \
                AND n.sys_version = b.trunk_head_content_key AND n.num = 0 \
               WHERE b.vo_id = ANY($1)) r \
         WHERE h.vo_id = r.vo_id AND h.trunk_head_content_key = r.trunk_head_content_key \
           AND h.root_archetype IS NULL AND r.archetype IS NOT NULL",
    )
    .bind(ids)
    .execute(&mut *tx)
    .await?
    .rows_affected())
}
