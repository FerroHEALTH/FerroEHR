// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The setup every pooled physical connection runs before it serves a query,
//! and the statement of it that a schema preparation runs too.
//! No openEHR spec governs persistence: our own design.

use sqlx::PgConnection;

/// The two settings of a session that one statement makes.
///
/// How often a backend running a statement checks that its client is still
/// connected, so a statement whose connection [`super::acquire::Lease`] closed stops
/// within this interval instead of running to its end. And, where the login may
/// set it, a server log without the DETAIL of a refused key, whose values can
/// be a patient's; [`super::pool::detailed_logs`] names the domains it stays on.
pub(super) const CLIENT_CHECK_AND_TERSE_LOG: &str = "SELECT \
     set_config('client_connection_check_interval', '1000', false), \
     CASE WHEN has_parameter_privilege('log_error_verbosity', 'SET') \
          THEN set_config('log_error_verbosity', 'terse', false) END";

/// The first `server_version_num` whose `jit` setting defaults to off.
const JIT_OFF_BY_DEFAULT: u32 = 190_000;

/// Everything a freshly-opened physical connection needs before it serves a
/// query: the domain's search path, the client-connection check, the terse
/// server log where the login may set it, the
/// statement-timeout backstop, the same bound on a session idle in a
/// transaction, and on `PostgreSQL` 18 the JIT off that 19 has by default.
///
/// One implementation for every pool, so a domain cannot drop a setting.
/// Dropping the timeout in particular silently disarms the DB-side
/// runaway-query guard, and a broken control must never look like a policy
/// outcome.
pub(super) async fn open_session(
    conn: &mut PgConnection,
    search_path: &'static str,
    statement_timeout: Option<&Vec<String>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(search_path).execute(&mut *conn).await?;
    // NOTE: PostgreSQL docs §20.3.1, `client_connection_check_interval`:
    // a backend whose client closed the connection stops its running query at the next check.
    // NOTE: PostgreSQL docs §19.8.2, `log_error_verbosity`: only a superuser, or a role with
    // the SET privilege on it, may change it.
    sqlx::query(CLIENT_CHECK_AND_TERSE_LOG)
        .execute(&mut *conn)
        .await?;
    // Session-level SETs on the physical connection, surviving every
    // checkout, where `SET LOCAL` would last one transaction: the statement
    // timeout, and the same bound on a session idle in a transaction, so no
    // stuck session holds an access fence's answer past it (#6851). `AssertSqlSafe` is audited:
    // PostgreSQL's `SET` takes no bind placeholder and the value is a `u64`
    // from our own configuration, never client input.
    for timeout in statement_timeout.into_iter().flatten() {
        sqlx::query(sqlx::AssertSqlSafe(timeout.clone()))
            .execute(&mut *conn)
            .await?;
    }
    if conn
        .server_version_num()
        .is_some_and(|found| found < JIT_OFF_BY_DEFAULT)
    {
        // NOTE: PostgreSQL 19 release notes, JIT is off by default; on 18 it is on (docs §19.7.4),
        // and a page read compiling for a second each exhausted the pools under a burst (#7435).
        sqlx::query("SET jit = off").execute(&mut *conn).await?;
    }
    Ok(())
}
