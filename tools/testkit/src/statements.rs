// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test server's `pg_stat_statements` table: a test's count of its own
//! statements, and the statements of dropped clones removed from the table.
//! No specification governs this: our own design.

use sqlx::{Acquire, PgConnection, PgPool, Postgres};

/// The oid of the database `name`, `None` when the server has none of that
/// name or the read fails.
async fn database_oid(admin: &mut PgConnection, name: &str) -> Option<sqlx::postgres::types::Oid> {
    // NOTE: our own design, the oid only lets a dropped database's statements go; without it they
    // stay counted, as before.
    sqlx::query_scalar("SELECT oid FROM pg_database WHERE datname = $1")
        .bind(name)
        .fetch_optional(admin)
        .await
        .ok()
        .flatten()
}

/// Drops the database `name` and removes the statements
/// `pg_stat_statements` counted in it.
///
/// # Errors
///
/// The [`sqlx::Error`] of the drop. A failure to remove the statements is
/// not one: the statements then stay counted.
pub(crate) async fn drop_database(admin: &mut PgConnection, name: &str) -> Result<(), sqlx::Error> {
    let oid = database_oid(admin, name).await;
    let sql = format!("DROP DATABASE IF EXISTS {name}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut *admin)
        .await?;
    if let Some(oid) = oid {
        drop(forget_statements(admin, oid).await);
    }
    Ok(())
}

/// Removes the statements `pg_stat_statements` counted in the dropped
/// database `oid` from the server's statement table, so a dropped clone's
/// statements do not fill it (`pg_stat_statements.max`) and push out the
/// statements a running test counts.
///
/// # Errors
///
/// The [`sqlx::Error`] of the statement, when the admin database has no
/// `pg_stat_statements` (a server without the module).
async fn forget_statements(
    admin: &mut PgConnection,
    oid: sqlx::postgres::types::Oid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_stat_statements_reset(0, $1, 0)")
        .bind(oid)
        .execute(admin)
        .await
        .map(drop)
}

/// Removes from the server's statement table the statements of every
/// database the server no longer holds: those of clones dropped before their
/// statements were removed with them, or by a process that ended first.
///
/// # Errors
///
/// The [`sqlx::Error`] of the statement, when the admin database has no
/// `pg_stat_statements` (a server without the module).
pub(crate) async fn forget_dropped_statements(admin: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(
        "SELECT pg_stat_statements_reset(0, s.dbid, 0) \
           FROM (SELECT DISTINCT dbid FROM pg_stat_statements \
                  WHERE dbid NOT IN (SELECT oid FROM pg_database)) s",
    )
    .execute(admin)
    .await
    .map(drop)
}

/// The evictions of the server's statement table since its last full reset.
///
/// It is `pg_stat_statements_info.dealloc`, read on `db` (a pool or a
/// connection), whose database has the extension. A test that reads the
/// statement counts reads this before and after its window: an eviction in
/// between may have dropped a statement it counts.
///
/// # Errors
///
/// The [`sqlx::Error`] of the read.
pub async fn statement_evictions<'c>(
    db: impl Acquire<'c, Database = Postgres>,
) -> Result<i64, sqlx::Error> {
    let mut conn = db.acquire().await?;
    sqlx::query_scalar("SELECT dealloc FROM pg_stat_statements_info")
        .fetch_one(&mut *conn)
        .await
}

/// Holds that the server counts every statement: `pg_stat_statements` is
/// loaded (`shared_preload_libraries`) with `pg_stat_statements.track = all`,
/// as the server `docker/ci-postgres/Dockerfile` starts.
///
/// # Errors
///
/// [`CountUnavailable::NotCounting`] on a server that does not, and
/// [`CountUnavailable::Read`] when the setting cannot be read.
pub async fn require_counting<'c>(
    db: impl Acquire<'c, Database = Postgres>,
) -> Result<(), CountUnavailable> {
    let mut conn = db.acquire().await.map_err(CountUnavailable::Read)?;
    // NOTE: PostgreSQL 19, "pg_stat_statements": its settings exist only once the module is
    // loaded, so the setting reads as NULL on a server that does not load it.
    let counting: bool = sqlx::query_scalar(
        "SELECT current_setting('pg_stat_statements.track', true) IS NOT DISTINCT FROM 'all'",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(CountUnavailable::Read)?;
    if counting {
        Ok(())
    } else {
        Err(CountUnavailable::NotCounting)
    }
}

/// Starts a test's count of its statements.
///
/// It holds that the server counts every statement ([`require_counting`]),
/// resets what `pg_stat_statements` counted in `db`'s database and returns
/// the evictions of the server's statement table so far
/// ([`statement_evictions`]), which [`assert_statements_kept`] compares at
/// the end of the count. All three run on one connection, taken before the
/// reset: a connection a pool opened after it would add its session setup
/// to the count. A test that reads the count again passes the same
/// connection, held across its window, for the same reason (#7506).
///
/// # Errors
///
/// [`CountUnavailable`] on a server that does not count every statement, or
/// when the reset or the read fails.
pub async fn statement_window<'c>(
    db: impl Acquire<'c, Database = Postgres>,
) -> Result<i64, CountUnavailable> {
    let mut conn = db.acquire().await.map_err(CountUnavailable::Read)?;
    require_counting(&mut *conn).await?;
    sqlx::query(
        "SELECT pg_stat_statements_reset(0, \
         (SELECT oid FROM pg_database WHERE datname = current_database()), 0)",
    )
    .execute(&mut *conn)
    .await
    .map_err(CountUnavailable::Read)?;
    statement_evictions(&mut *conn)
        .await
        .map_err(CountUnavailable::Read)
}

/// Why a test cannot count its statements.
#[derive(thiserror::Error)]
pub enum CountUnavailable {
    /// The server does not load `pg_stat_statements` with `track = all`.
    #[error(
        "the test server does not count every statement: the statement budgets need \
         pg_stat_statements in shared_preload_libraries with pg_stat_statements.track = all, \
         as the server docker/ci-postgres/Dockerfile starts; run that image, or start your \
         server with its settings"
    )]
    NotCounting,
    /// The setting, the reset or the evictions could not be read.
    #[error("the statement counts could not be read or reset")]
    Read(#[source] sqlx::Error),
}

// NOTE: our own design, a test's `expect` prints the Debug form, so it carries the message.
impl std::fmt::Debug for CountUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotCounting => write!(f, "{self}"),
            Self::Read(source) => write!(f, "{self}: {source:?}"),
        }
    }
}

/// Holds that the server's statement table evicted nothing in a count.
///
/// The count began with `since` evictions ([`statement_window`]); with none
/// since, it holds every statement the test ran. A count read across an
/// eviction may have lost statements, so a budget it checks would pass a
/// regression.
///
/// # Errors
///
/// The [`sqlx::Error`] of the read, and [`StatementsEvicted`] with both
/// counts when the table evicted statements in the window.
pub async fn assert_statements_kept<'c>(
    db: impl Acquire<'c, Database = Postgres>,
    since: i64,
) -> Result<(), StatementsEvicted> {
    let now = statement_evictions(db)
        .await
        .map_err(StatementsEvicted::Read)?;
    if now == since {
        Ok(())
    } else {
        Err(StatementsEvicted::Evicted { since, now })
    }
}

/// Why a count of statements cannot be trusted.
#[derive(Debug, thiserror::Error)]
pub enum StatementsEvicted {
    /// The evictions could not be read.
    #[error("the evictions of pg_stat_statements could not be read")]
    Read(#[source] sqlx::Error),
    /// The table evicted statements while the test counted them.
    #[error(
        "pg_stat_statements evicted statements while the test counted them ({since} evictions \
         before, {now} after), so the count may have lost some: the server's \
         pg_stat_statements.max is too small for the run (tools/testkit/src/server_settings.rs, \
         docker/ci-postgres/Dockerfile)"
    )]
    Evicted {
        /// The evictions when the count began.
        since: i64,
        /// The evictions when it ended.
        now: i64,
    },
}

/// Makes `pg_stat_statements` count the plans of each statement
/// (`pg_stat_statements.track_planning`) in the sessions that connect to
/// `pool`'s database from now on.
///
/// # Errors
///
/// The [`sqlx::Error`] of the statement, when the role may not set the
/// parameter on the database.
pub async fn track_planning(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(
        "DO $$ BEGIN EXECUTE format('ALTER DATABASE %I SET pg_stat_statements.track_planning = on', \
         current_database()); END $$",
    )
    .execute(pool)
    .await
    .map(drop)
}
