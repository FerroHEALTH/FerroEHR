// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O for the kind of the party containers a demographic write names,
//! and for whether a relationship container ever held a care relationship.
//!
//! No openEHR spec governs the read: our own design.

use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::storage::error::StorageError;

/// The stored kind of each of `vo_ids` this store holds, read on `conn` (a
/// commit's transaction sees the objects it has written itself).
///
/// The ids are read by their subscripts, so the plan cache settles on a
/// generic plan (#6392).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn kinds(
    conn: &mut PgConnection,
    vo_ids: &[Uuid],
) -> Result<Vec<(Uuid, String)>, StorageError> {
    if vo_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "SELECT h.vo_id, h.kind FROM generate_subscripts($1::uuid[], 1) AS g (i) \
         JOIN vo_head h ON h.vo_id = ($1::uuid[])[g.i]",
    )
    .bind(vo_ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("vo_id")?, r.try_get("kind")?)))
        .collect::<Result<_, StorageError>>()
}

/// Whether a stored version of the container `vo_id` names the
/// `under_care_of` code, read on `conn`.
///
/// Only such a container needs a care relationship decision. The stored text
/// is our own canonical rendering, which escapes no ASCII.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn names_care(conn: &mut PgConnection, vo_id: Uuid) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM version v WHERE v.vo_id = $1 \
         AND strpos(v.body, '\"under_care_of\"') > 0)",
    )
    .bind(vo_id)
    .fetch_one(&mut *conn)
    .await?)
}

/// Those of `vo_ids` a stored version of which names the `under_care_of`
/// code, as [`names_care`] reads one, read on `conn` in one statement.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn naming_care(
    conn: &mut PgConnection,
    vo_ids: &[Uuid],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT o.vo_id FROM unnest($1::uuid[]) AS o (vo_id) WHERE EXISTS (SELECT FROM version v \
         WHERE v.vo_id = o.vo_id AND strpos(v.body, '\"under_care_of\"') > 0)",
    )
    .bind(vo_ids)
    .fetch_all(&mut *conn)
    .await?)
}
