// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A migration that finds its table held steps back and tries again, so the
//! servers that still serve go on (#8652).
//!
//! A statement that waits for `ACCESS EXCLUSIVE` stands in the lock queue, and
//! every later read and write of the table queues behind it (PostgreSQL 18,
//! §13.3 "Explicit Locking"). `lock_timeout` bounds that wait and nothing else,
//! so it cuts off no work (§19.11.1). A migration file is one transaction with
//! its line in the bookkeeping, so a refused one leaves nothing behind, and
//! each file has its own patience.
//!
//! A file that builds an index beside the commits is one `CREATE INDEX
//! CONCURRENTLY` outside a transaction (PostgreSQL 18, "Building Indexes
//! Concurrently"). Nothing queues behind its waits, so it waits as long as the
//! patience is, and what a refused one leaves is dropped before the next
//! attempt. No openEHR spec governs migrations: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::convert::Infallible;
use std::fmt;
use std::time::{Duration, Instant};

use sqlx::migrate::{Migrate as _, MigrateError, Migration, Migrator};
use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions as _, Connection as _, PgConnection};

use crate::db::DbError;

/// The bookkeeping of a set, in the schema the search path names first.
const LEDGER: &str = "_sqlx_migrations";

/// How long a migration waits for its locks.
#[derive(Debug, Clone, Copy)]
pub(super) struct LockWaits {
    /// The `lock_timeout` of one attempt, where the operator set none.
    ///
    /// Longer than the one second of `deadlock_timeout`, at which a session that
    /// waits looks at what is in its way and interrupts an autovacuum
    /// (PostgreSQL 18, §19.12 and §24.1.6).
    pub(super) attempt: Duration,
    /// How long after the first refusal of a file it gives up, and how long a
    /// concurrent build waits for one transaction.
    pub(super) patience: Duration,
    /// How often a file that runs says so, and what waits for it.
    pub(super) tell: Duration,
}

impl Default for LockWaits {
    fn default() -> Self {
        Self {
            attempt: Duration::from_secs(2),
            patience: Duration::from_mins(5),
            tell: Duration::from_secs(30),
        }
    }
}

/// The pause after refusal number `refusals`: two seconds more each time, up to
/// fifteen.
fn pause(refusals: u32) -> Duration {
    Duration::from_secs(u64::from(refusals.saturating_mul(2).min(15)))
}

impl LockWaits {
    /// Whether a file gives up at a refusal with `state`, `since` after its first one.
    ///
    /// `patient` says that the `lock_timeout` was the patience itself, as it is for a
    /// concurrent build: a wait it ended is over. A deadlock at the end of a build is
    /// tried again however long the build took, since building is no wait (#8510).
    fn spent(&self, patient: bool, state: Option<&str>, since: Duration) -> bool {
        (patient && state == Some("55P03")) || since >= self.patience
    }
}

/// The session a migration waited for.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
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
    /// Its transaction, to know when that has ended; `None` when it holds no
    /// lock on the table itself.
    transaction: Option<String>,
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
pub struct Waited(pub Option<Box<Blocker>>);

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
const BLOCKER: &str = "SELECT n.nspname || '.' || c.relname AS relation, b.pid, \
            nullif(a.application_name, '') AS application, \
            extract(epoch FROM clock_timestamp() - a.xact_start)::bigint AS open_seconds, \
            (SELECT h.virtualtransaction FROM pg_locks h \
              WHERE h.granted AND h.relation = w.relation AND coalesce(h.pid, 0) = b.pid \
              LIMIT 1) AS transaction \
     FROM pg_locks w \
     CROSS JOIN LATERAL unnest(pg_blocking_pids(w.pid)) AS b(pid) \
     LEFT JOIN pg_stat_activity a ON a.pid = b.pid \
     LEFT JOIN pg_class c ON c.oid = w.relation \
     LEFT JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE w.pid = $1 AND NOT w.granted \
     ORDER BY a.xact_start NULLS LAST, b.pid LIMIT 1";

/// The session the backend `waiting` waits for now, read over `conn`.
async fn blocker_of(conn: &mut PgConnection, waiting: i32) -> Result<Option<Blocker>, sqlx::Error> {
    sqlx::query_as(BLOCKER)
        .bind(waiting)
        .fetch_optional(conn)
        .await
}

/// Whether the transaction that `blocker` had open is open still.
async fn still_open(
    conn: &mut PgConnection,
    blocker: Option<&Blocker>,
) -> Result<bool, sqlx::Error> {
    let Some(transaction) = blocker.and_then(|blocker| blocker.transaction.as_deref()) else {
        return Ok(false);
    };
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE granted AND virtualtransaction = $1)",
    )
    .bind(transaction)
    .fetch_one(conn)
    .await
}

/// The tables whose readers or writers wait for a running migration.
#[derive(Debug, sqlx::FromRow)]
struct Held {
    /// Those that are neither read nor written meanwhile.
    closed: Option<String>,
    /// Those that are read and not written.
    read_only: Option<String>,
}

impl fmt::Display for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.closed, &self.read_only) {
            (None, None) => f.write_str("no read and no write waits for it"),
            (Some(closed), None) => write!(f, "reads and writes of {closed} wait"),
            (None, Some(open)) => write!(f, "writes of {open} wait and reads go on"),
            (Some(closed), Some(open)) => write!(
                f,
                "reads and writes of {closed} wait, and writes of {open} wait while its reads go on"
            ),
        }
    }
}

/// The tables the backend `$1` has locked against others. A table its own
/// transaction made is not among them: no other session sees it.
const HELD: &str = "SELECT string_agg(name, ', ' ORDER BY name) FILTER (WHERE closed) AS closed, \
            string_agg(name, ', ' ORDER BY name) FILTER (WHERE NOT closed) AS read_only \
     FROM (SELECT n.nspname || '.' || c.relname AS name, \
                  bool_or(l.mode = 'AccessExclusiveLock') AS closed \
             FROM pg_locks l \
             JOIN pg_database d ON d.oid = l.database AND d.datname = current_database() \
             JOIN pg_class c ON c.oid = l.relation AND c.relkind IN ('r', 'p', 'm', 'v') \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
            WHERE l.pid = $1 AND l.granted \
              AND l.mode IN ('AccessExclusiveLock', 'ExclusiveLock', 'ShareRowExclusiveLock', \
                             'ShareLock') \
            GROUP BY 1) held";

/// The SQLSTATE the server ended a migration with, or `None` for any other failure.
fn state_of(error: &MigrateError) -> Option<Cow<'_, str>> {
    match error {
        MigrateError::ExecuteMigration(sqlx::Error::Database(refusal), _)
        | MigrateError::Execute(sqlx::Error::Database(refusal)) => refusal.code(),
        _ => None,
    }
}

/// Whether `state` says that `PostgreSQL` did not give the migrator a lock it asked for.
///
/// `lock_not_available` is what `lock_timeout` raises, and a migration chosen
/// as the victim of a deadlock is as whole and as repeatable (PostgreSQL 18,
/// Appendix A, 55P03 and 40P01). `bounded` says that the file ran under the
/// `statement_timeout` of [`catches_its_refusal`], which raises 57014.
fn refused_lock(state: Option<&str>, bounded: bool) -> bool {
    match state {
        Some("55P03" | "40P01") => true,
        Some("57014") => bounded,
        _ => false,
    }
}

/// Whether the file catches the refusal of its lock and asks again itself, so
/// that no `lock_timeout` ends it: a `statement_timeout` does.
fn catches_its_refusal(migration: &Migration) -> bool {
    migration.sql.as_str().contains("WHEN lock_not_available")
}

/// The index the concurrent build in `sql` makes; its comments may name others.
fn built_index(sql: &str) -> Option<&str> {
    sql.lines()
        .find_map(|line| line.strip_prefix("CREATE INDEX CONCURRENTLY IF NOT EXISTS "))?
        .split_whitespace()
        .next()
}

/// Drops what an attempt at the concurrent build in `sql` left: an index that is
/// not valid serves no read, and `IF NOT EXISTS` would keep it.
async fn drop_unfinished(conn: &mut PgConnection, sql: &str) -> Result<(), sqlx::Error> {
    let unfinished: Option<String> = sqlx::query_scalar(
        "SELECT format('DROP INDEX CONCURRENTLY %I.%I', n.nspname, c.relname) \
         FROM pg_index i \
         JOIN pg_class c ON c.oid = i.indexrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE NOT i.indisvalid AND n.nspname = current_schema() \
           AND c.relname::text = $1",
    )
    .bind(built_index(sql))
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(statement) = unfinished {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Sets the `lock_timeout` of the session.
async fn wait_at_most(conn: &mut PgConnection, bound: Duration) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('lock_timeout', $1, false)")
        .bind(format!("{}ms", bound.as_millis()))
        .execute(conn)
        .await?;
    Ok(())
}

/// One migration file on its way into the store.
struct File<'a> {
    /// The set the file belongs to.
    migrator: &'a Migrator,
    migration: &'a Migration,
    /// The file as `<schema>/<number>`.
    name: String,
    /// The migrator's backend.
    backend: i32,
    /// The same database, for the connection that watches.
    options: &'a PgConnectOptions,
    waits: LockWaits,
    /// Whether the operator set no `lock_timeout`, so that [`LockWaits`] holds.
    ours: bool,
}

impl File<'_> {
    /// Applies the file once.
    async fn attempt(&self, conn: &mut PgConnection) -> Result<(), MigrateError> {
        if self.migration.no_tx {
            drop_unfinished(conn, self.migration.sql.as_str()).await?;
        }
        self.migrator.run_to(self.migration.version, conn).await
    }

    /// Applies the file, and after a refusal tries again once the transaction
    /// in its way has ended.
    async fn run(&self, conn: &mut PgConnection) -> Result<(), DbError> {
        let bounded = catches_its_refusal(self.migration);
        if bounded {
            sqlx::query(
                "SELECT set_config('statement_timeout', current_setting('lock_timeout'), false)",
            )
            .execute(&mut *conn)
            .await?;
        }
        let patient = self.migration.no_tx && self.ours;
        if patient {
            wait_at_most(conn, self.waits.patience).await?;
        }
        let mut refusals: u32 = 0;
        let mut first: Option<Instant> = None;
        loop {
            let mut seen = None;
            let outcome = tokio::select! {
                biased;
                outcome = self.attempt(conn) => outcome,
                never = self.watch(&mut seen) => match never {},
            };
            let Err(source) = outcome else { break };
            let state = state_of(&source).map(Cow::into_owned);
            if !refused_lock(state.as_deref(), bounded) {
                return Err(DbError::Migrate(source));
            }
            // sqlx sends the ROLLBACK with the next message, and the pause is no place for an
            // open transaction.
            conn.ping().await?;
            let first = *first.get_or_insert_with(Instant::now);
            if self.waits.spent(patient, state.as_deref(), first.elapsed()) {
                return Err(self.gives_up(seen, source));
            }
            refusals = refusals.saturating_add(1);
            let pause = pause(refusals);
            tracing::warn!(
                migration = self.name,
                attempt = refusals,
                waits_for = %Waited(seen.clone()),
                "a migration could not have its lock and let the waiting reads and writes pass; it \
                 tries again once that transaction has ended, in {} s at the earliest",
                pause.as_secs()
            );
            tokio::time::sleep(pause).await;
            while still_open(conn, seen.as_deref()).await? {
                if first.elapsed() >= self.waits.patience {
                    return Err(self.gives_up(seen, source));
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
        if patient {
            wait_at_most(conn, self.waits.attempt).await?;
        }
        if bounded {
            sqlx::query("RESET statement_timeout")
                .execute(&mut *conn)
                .await?;
        }
        Ok(())
    }

    fn gives_up(&self, seen: Option<Box<Blocker>>, source: MigrateError) -> DbError {
        DbError::MigrationBlocked {
            migration: self.name.clone(),
            waited: Waited(seen),
            source,
        }
    }

    /// Keeps in `seen` whom the file waits for, and logs what waits for the
    /// file while it runs, over a connection of its own, until it is dropped.
    ///
    /// It only informs: what it cannot read is a trace event, and the migration
    /// goes on without it.
    async fn watch(&self, seen: &mut Option<Box<Blocker>>) -> Infallible {
        let started = Instant::now();
        let watched = async {
            // Most files are done before this, and need no connection.
            tokio::time::sleep(Duration::from_millis(250)).await;
            let mut conn = self.options.connect().await?;
            let mut told = started;
            loop {
                let blocker = blocker_of(&mut conn, self.backend).await?.map(Box::new);
                if told.elapsed() >= self.waits.tell {
                    told = Instant::now();
                    let held: Held = sqlx::query_as(HELD)
                        .bind(self.backend)
                        .fetch_one(&mut conn)
                        .await?;
                    let waits_for = blocker.clone().map(|blocker| Waited(Some(blocker)));
                    tracing::warn!(
                        migration = self.name,
                        waits_for = waits_for.as_ref().map(tracing::field::display),
                        "a migration has run for {} s and goes on: {held}",
                        started.elapsed().as_secs()
                    );
                }
                if blocker.is_some() {
                    *seen = blocker;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        let Err::<Infallible, sqlx::Error>(error) = watched.await;
        tracing::debug!(%error, "reading what the migration waits for failed");
        std::future::pending().await
    }
}

/// Runs the set `migrator` of `schema` over `conn`, file by file, and tries a
/// file that could not have its lock again, after a pause in which the waiting
/// reads and writes go on.
///
/// A `lock_timeout` the operator set stays in force; `0` waits without a bound
/// when it is set for the role, the database or the DSN. `options` reach the
/// same database, for the connection that watches a file.
///
/// # Errors
/// [`DbError::MigrationBlocked`] when a file is still refused its lock
/// [`LockWaits::patience`] after its first refusal, [`DbError::Migrate`] when a
/// migration fails for any other reason, and [`DbError::Sqlx`] when a setting
/// cannot be read or set.
pub(super) async fn run_set(
    conn: &mut PgConnection,
    options: &PgConnectOptions,
    schema: &'static str,
    migrator: &Migrator,
    waits: LockWaits,
) -> Result<(), DbError> {
    let (backend, unset): (i32, bool) = sqlx::query_as(
        "SELECT pg_backend_pid(), setting = '0' AND source NOT IN \
                ('database', 'user', 'database user', 'client', 'session') \
         FROM pg_settings WHERE name = 'lock_timeout'",
    )
    .fetch_one(&mut *conn)
    .await?;
    if unset {
        wait_at_most(conn, waits.attempt).await?;
    }
    conn.ensure_migrations_table(LEDGER).await?;
    let applied: BTreeSet<i64> = conn
        .list_applied_migrations(LEDGER)
        .await?
        .into_iter()
        .map(|migration| migration.version)
        .collect();
    let pending = migrator
        .iter()
        .filter(|migration| !applied.contains(&migration.version));
    for migration in pending {
        let file = File {
            migrator,
            migration,
            name: format!("{schema}/{:04}", migration.version),
            backend,
            options,
            waits,
            ours: unset,
        };
        file.run(conn).await?;
    }
    // Nothing is left to apply: this holds the applied files against the set.
    migrator.run(&mut *conn).await?;
    if unset {
        sqlx::query("RESET lock_timeout")
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
