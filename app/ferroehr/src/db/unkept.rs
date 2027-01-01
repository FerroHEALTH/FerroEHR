// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one place a statement runs unnamed, so PostgreSQL plans it for its
//! values and the connection keeps nothing of it.
//!
//! sqlx prepares such a statement in one exchange and executes it in the next.
//! The unnamed statement lasts until the next one is prepared on the session
//! (PostgreSQL 18, "Message Flow", "Extended Query"), so both exchanges stand in
//! one transaction. `scripts/checks/unnamed-statements.sh` refuses an unnamed
//! statement anywhere else. No openEHR spec governs this: our own design.

use sea_query_sqlx::SqlxValues;
use sqlx::postgres::PgRow;
use sqlx::{Connection as _, PgConnection, SqlSafeStr};

/// The rows of `sql` bound to `values`, planned for them.
///
/// # Errors
/// The error of the database when it refuses the statement or its transaction.
pub async fn rows(
    conn: &mut PgConnection,
    sql: impl SqlSafeStr + Send,
    values: SqlxValues,
) -> Result<Vec<PgRow>, sqlx::Error> {
    let mut tx = conn.begin().await?;
    let rows = sqlx::query_with(sql, values)
        .persistent(false)
        .fetch_all(&mut *tx)
        .await?;
    // NOTE: our own design (#5762), the end of a transaction that only reads: nothing is written.
    tx.commit().await?;
    Ok(rows)
}

/// The one value of the one row `sql` answers, bound to `values` and planned
/// for them.
///
/// # Errors
/// As [`rows`], and [`sqlx::Error::RowNotFound`] when it answers no row.
pub async fn scalar<T>(
    conn: &mut PgConnection,
    sql: impl SqlSafeStr + Send,
    values: SqlxValues,
) -> Result<T, sqlx::Error>
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    let rows = rows(conn, sql, values).await?;
    sqlx::Row::try_get(rows.first().ok_or(sqlx::Error::RowNotFound)?, 0)
}
