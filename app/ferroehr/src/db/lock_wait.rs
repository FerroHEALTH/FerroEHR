// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A migration that finds its table held steps back and tries again, so the
//! servers that still serve go on (#8652).
//!
//! A statement that waits for `ACCESS EXCLUSIVE` stands in the lock queue, and
//! every later read and write of the table queues behind it (PostgreSQL 18,
//! §13.3 "Explicit Locking"). `lock_timeout` bounds that wait and nothing else,
//! so it cuts off no work (§19.11.1). A migration file is one transaction with
//! its line in the bookkeeping, so a refused one leaves nothing behind. No
//! openEHR spec governs migrations: our own design.

use std::convert::Infallible;
use std::fmt;
use std::time::{Duration, Instant};

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions as _, PgConnection};

use crate::db::DbError;

/// How long a migration waits for its locks.
#[derive(Debug, Clone, Copy)]
pub(super) struct LockWaits {
    /// The `lock_timeout` of one attempt, where the operator set none.
    ///
    /// Longer than the one second of `deadlock_timeout`, at which a session that
    /// waits looks at what is in its way and interrupts an autovacuum
    /// (PostgreSQL 18, §19.12 and §24.1.6).
    pub(super) attempt: Duration,
    /// How long after the first refusal a refused attempt is the last one.
    pub(super) patience: Duration,
}

impl Default for LockWaits {
    fn default() -> Self {
        Self {
            attempt: Duration::from_secs(2),
            patience: Duration::from_mins(5),
        }
    }
}

/// The pause after refusal number `refusals`: two seconds more each time, up to
/// fifteen.
fn pause(refusals: u32) -> Duration {
    Duration::from_secs(u64::from(refusals.saturating_mul(2).min(15)))
}

/// The session a migration waited for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    /// The table the migration asked for; `None` when it waited for a row or
    /// for another lock that is no table's.
    pub relation: Option<String>,
    /// The backend's process id; 0 for a prepared transaction.
    pub pid: i32,
    /// Its `application_name`, when set.
    pub application: Option<String>,
    /// How many seconds its transaction is open, when the migrating role may
    /// see it (`pg_read_all_stats`).
    pub open_seconds: Option<i64>,
}

impl fmt::Display for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.relation {
            Some(relation) => write!(f, "`{relation}` is held by ")?,
            None => f.write_str("a row or an object is held by ")?,
        }
        if self.pid == 0 {
            return f.write_str("a prepared transaction (see pg_prepared_xacts)");
        }
        write!(f, "the session with pid {}", self.pid)?;
        if let Some(application) = &self.application {
            write!(f, " of `{application}`")?;
        }
        if let Some(seconds) = self.open_seconds {
            write!(f, ", in a transaction open for {seconds} s")?;
        }
        Ok(())
    }
}

/// What a migration that gave up waited for, for a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waited(pub Option<Blocker>);

impl fmt::Display for Waited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(blocker) => blocker.fmt(f),
            None => f.write_str("the session that holds the lock was not seen"),
        }
    }
}

/// The oldest transaction the backend `$1` waits for, and the table it asked
/// for. It reads no query text.
const BLOCKER: &str = "SELECT n.nspname || '.' || c.relname, b.pid, \
            nullif(a.application_name, ''), \
            extract(epoch FROM clock_timestamp() - a.xact_start)::bigint \
     FROM pg_locks w \
     CROSS JOIN LATERAL unnest(pg_blocking_pids(w.pid)) AS b(pid) \
     LEFT JOIN pg_stat_activity a ON a.pid = b.pid \
     LEFT JOIN pg_class c ON c.oid = w.relation \
     LEFT JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE w.pid = $1 AND NOT w.granted \
     ORDER BY a.xact_start NULLS LAST, b.pid LIMIT 1";

/// The session the backend `waiting` waits for now, read over `conn`.
async fn blocker_of(conn: &mut PgConnection, waiting: i32) -> Result<Option<Blocker>, sqlx::Error> {
    let row: Option<(Option<String>, i32, Option<String>, Option<i64>)> = sqlx::query_as(BLOCKER)
        .bind(waiting)
        .fetch_optional(conn)
        .await?;
    Ok(
        row.map(|(relation, pid, application, open_seconds)| Blocker {
            relation,
            pid,
            application,
            open_seconds,
        }),
    )
}

/// Keeps in `seen` whom the backend `waiting` waits for, over a connection of
/// its own, until it is dropped.
///
/// It only informs: what it cannot read is a trace event, and the migration
/// goes on without it.
async fn watch(options: &PgConnectOptions, waiting: i32, seen: &mut Option<Blocker>) -> Infallible {
    let watched = async {
        let mut conn = options.connect().await?;
        loop {
            if let Some(blocker) = blocker_of(&mut conn, waiting).await? {
                *seen = Some(blocker);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    let ended: Result<Infallible, sqlx::Error> = watched.await;
    if let Err(error) = ended {
        tracing::debug!(%error, "reading what the migration waits for failed");
    }
    std::future::pending().await
}

/// The migration `error` refused, when `PostgreSQL` did not give it a lock:
/// `Some(None)` for a lock taken outside a migration file.
///
/// `lock_not_available` is what `lock_timeout` raises, and a migration chosen
/// as the victim of a deadlock is as whole and as repeatable (PostgreSQL 18,
/// Appendix A, 55P03 and 40P01).
fn refused_lock(error: &MigrateError) -> Option<Option<i64>> {
    let (cause, version) = match error {
        MigrateError::ExecuteMigration(cause, version) => (cause, Some(*version)),
        MigrateError::Execute(cause) => (cause, None),
        _ => return None,
    };
    let sqlx::Error::Database(refusal) = cause else {
        return None;
    };
    matches!(refusal.code().as_deref(), Some("55P03" | "40P01")).then_some(version)
}

/// Runs the set `migrator` of `schema` over `conn`, and tries a migration that
/// could not have its lock again, after a pause in which the waiting reads and
/// writes go on.
///
/// A `lock_timeout` the operator set, on the role, the database or the DSN,
/// stays in force; `0` there waits without a bound. `options` reach the same
/// database, for the connection that names whom a repeated attempt waits for.
///
/// # Errors
/// [`DbError::MigrationBlocked`] when an attempt is refused its lock after
/// [`LockWaits::patience`], [`DbError::Migrate`] when a migration fails for
/// any other reason, and [`DbError::Sqlx`] when a setting cannot be read or set.
pub(super) async fn run_set(
    conn: &mut PgConnection,
    options: &PgConnectOptions,
    schema: &'static str,
    migrator: &Migrator,
    waits: LockWaits,
) -> Result<(), DbError> {
    let (waiting, unset): (i32, bool) = sqlx::query_as(
        "SELECT pg_backend_pid(), source = 'default' FROM pg_settings WHERE name = 'lock_timeout'",
    )
    .fetch_one(&mut *conn)
    .await?;
    if unset {
        sqlx::query("SELECT set_config('lock_timeout', $1, false)")
            .bind(format!("{}ms", waits.attempt.as_millis()))
            .execute(&mut *conn)
            .await?;
    }
    let mut refusals: u32 = 0;
    let mut first: Option<Instant> = None;
    let mut seen = None;
    loop {
        let outcome = if refusals == 0 {
            migrator.run(&mut *conn).await
        } else {
            tokio::select! {
                biased;
                outcome = migrator.run(&mut *conn) => outcome,
                never = watch(options, waiting, &mut seen) => match never {},
            }
        };
        let Err(error) = outcome else { break };
        let Some(version) = refused_lock(&error) else {
            return Err(DbError::Migrate(error));
        };
        let migration = version.map_or_else(
            || schema.to_owned(),
            |version| format!("{schema}/{version:04}"),
        );
        if first.get_or_insert_with(Instant::now).elapsed() >= waits.patience {
            return Err(DbError::MigrationBlocked {
                migration,
                waited: Waited(seen),
                source: error,
            });
        }
        refusals = refusals.saturating_add(1);
        let pause = pause(refusals);
        tracing::warn!(
            migration,
            attempt = refusals,
            waits_for = %Waited(seen.clone()),
            "a migration could not have its lock and let the waiting reads and writes pass; it \
             tries again in {} s",
            pause.as_secs()
        );
        tokio::time::sleep(pause).await;
    }
    if unset {
        sqlx::query("RESET lock_timeout")
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
