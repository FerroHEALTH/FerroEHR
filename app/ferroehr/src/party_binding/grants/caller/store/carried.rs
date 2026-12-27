// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The writer of a holder's head as the caller facts read it ([`super::WRITER`]),
//! and the writer a version the server committed for another party carries
//! (`binding_carried_writer`, #7250). No openEHR spec governs the side table:
//! our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::WRITER;
use crate::storage::error::StorageError;

/// The party that wrote the latest version of `holder` ([`WRITER`]), on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn writer(
    conn: &mut PgConnection,
    holder: Uuid,
) -> Result<Option<Uuid>, StorageError> {
    Ok(
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {WRITER}")))
            .bind(holder)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// Records `writer` as the writer of each of `carried`, a version the server
/// committed holding what `writer` wrote, as `(container, sys_version)`, and
/// gives the facts those versions hold that writer, on the commit
/// transaction `tx` that wrote them and stamped their parties.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn carry_writer(
    tx: &mut PgConnection,
    writer: Option<Uuid>,
    carried: &[(Uuid, i32)],
) -> Result<(), StorageError> {
    let (containers, versions): (Vec<Uuid>, Vec<i32>) = carried.iter().copied().unzip();
    sqlx::query(
        "INSERT INTO binding_carried_writer (vo_id, sys_version, writer_id) \
         SELECT c.vo_id, c.sys_version, $3 FROM unnest($1::uuid[], $2::integer[]) \
             AS c(vo_id, sys_version)",
    )
    .bind(&containers)
    .bind(&versions)
    .bind(writer)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE binding_caller_fact SET writer_id = $2 WHERE holder_id = ANY($1)")
        .bind(&containers)
        .bind(writer)
        .execute(&mut *tx)
        .await?;
    Ok(())
}
