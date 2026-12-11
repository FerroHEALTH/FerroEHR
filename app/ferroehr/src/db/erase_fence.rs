// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The other sessions an erase refuses to run beside.
//!
//! `DROP SCHEMA … CASCADE` locks every object it drops as it reaches it, so a
//! transaction of a server that is still connected can hold one object while
//! it waits for another the drop already holds, and `PostgreSQL` then aborts
//! one of the two (PostgreSQL 18, §13.3.4 Deadlocks). An erase therefore runs
//! only while no other session is connected to the database, as the
//! decommissioning procedure asks. No openEHR spec governs this: our own
//! design.

use std::fmt;
use std::time::{Duration, Instant};

use sqlx::PgConnection;

use crate::db::{DbConfig, DbError, close_quietly, migration_connection, preparation_plan};

/// How long an erase waits for the other sessions to leave before it refuses,
/// which covers a connection that was closed a moment before and whose backend
/// has not exited yet.
const DEPARTURE: Duration = Duration::from_secs(5);

/// The pause between two reads of the connected sessions.
const RECHECK: Duration = Duration::from_millis(250);

/// Every other session connected to the current database. A server process
/// that serves no login, autovacuum among them, carries no `usesysid` and is
/// not counted (PostgreSQL 18, §27.2.3 `pg_stat_activity`).
const OTHER_SESSIONS: &str = "SELECT pid, usename::text, nullif(application_name, '') \
     FROM pg_stat_activity \
     WHERE datname = current_database() AND pid <> pg_backend_pid() \
       AND usesysid IS NOT NULL \
     ORDER BY pid";

/// One other session connected to a database an erase would drop schemas in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedSession {
    /// The backend's process id.
    pub pid: i32,
    /// The role it authenticated as.
    pub role: Option<String>,
    /// Its `application_name`, when set and visible to the erasing role.
    pub application: Option<String>,
}

/// The other sessions an erase found connected, as one list for a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedSessions(pub Vec<ConnectedSession>);

impl fmt::Display for ConnectedSessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, session) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            write!(f, "pid {}", session.pid)?;
            if let Some(role) = &session.role {
                write!(f, " as `{role}`")?;
            }
            if let Some(application) = &session.application {
                write!(f, " (`{application}`)")?;
            }
        }
        Ok(())
    }
}

/// Waits up to five seconds for every other session to leave the database
/// `conn` reaches, reading on autocommit so each read sees the sessions of
/// that moment.
///
/// # Errors
/// [`DbError::SessionsConnected`] when other sessions are still connected
/// after five seconds, and [`DbError::Sqlx`] when a read fails.
pub(super) async fn await_alone(conn: &mut PgConnection, database: &str) -> Result<(), DbError> {
    let started = Instant::now();
    loop {
        let rows: Vec<(i32, Option<String>, Option<String>)> =
            sqlx::query_as(OTHER_SESSIONS).fetch_all(&mut *conn).await?;
        if rows.is_empty() {
            return Ok(());
        }
        if started.elapsed() >= DEPARTURE {
            return Err(DbError::SessionsConnected {
                database: database.to_owned(),
                sessions: ConnectedSessions(
                    rows.into_iter()
                        .map(|(pid, role, application)| ConnectedSession {
                            pid,
                            role,
                            application,
                        })
                        .collect(),
                ),
            });
        }
        tokio::time::sleep(RECHECK).await;
    }
}

/// Refuses an erase while another session is connected to any database the
/// domains reach, before anything is deleted.
///
/// It connects as [`crate::db::erase_schema`] does, one credential per
/// database, and waits up to five seconds in each.
///
/// # Errors
/// [`DbError::SessionsConnected`] naming the first database another session
/// is still connected to, [`DbError::DomainMigratorElsewhere`] when a
/// domain's migration credential and its runtime DSN reach different
/// databases, and [`DbError::Sqlx`] when a connection or a read fails.
pub async fn refuse_connected_sessions(settings: &DbConfig) -> Result<(), DbError> {
    for group in preparation_plan(settings).await? {
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = async {
            let database: String = sqlx::query_scalar("SELECT current_database()::text")
                .fetch_one(&mut conn)
                .await?;
            await_alone(&mut conn, &database).await
        }
        .await;
        close_quietly(conn).await;
        outcome?;
    }
    Ok(())
}
