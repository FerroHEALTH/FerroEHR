// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Waiting until the writes of a test stand behind a lock the test holds.
//!
//! A test that shows what contending writes answer holds a lock they need,
//! spawns them and gives the lock back once each has reached it. `PostgreSQL`
//! says when that is: a session that waits on a heavyweight lock has the
//! `wait_event_type` `Lock` (`PostgreSQL` 18, "The Cumulative Statistics System",
//! <https://www.postgresql.org/docs/18/monitoring-stats.html#MONITORING-PG-STAT-ACTIVITY-VIEW>).
//! No specification governs this: our own design.

use std::time::{Duration, Instant};

use sqlx::{Connection as _, PgConnection, PgPool};

use crate::TestkitError;

/// How long the writes have to reach the lock, far past what a loaded machine
/// takes, so a write that never waits fails the test by name.
const DEADLINE: Duration = Duration::from_mins(1);

/// How long a look waits for the next one.
const AGAIN: Duration = Duration::from_millis(10);

/// Waits until `sessions` client sessions of the database `pool` reaches wait on
/// a lock.
///
/// It looks through a connection of its own, since the lock and the writes can
/// hold every connection of the pool.
///
/// # Errors
///
/// Returns [`TestkitError::NotQueued`] when fewer sessions wait at the deadline,
/// and [`TestkitError::Sqlx`] when the server does not answer.
pub async fn queued(pool: &PgPool, sessions: usize) -> Result<(), TestkitError> {
    let options = pool.connect_options();
    let mut own = PgConnection::connect_with(&options).await?;
    let start = Instant::now();
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock' \
               AND backend_type = 'client backend'",
        )
        .fetch_one(&mut own)
        .await?;
        if usize::try_from(waiting).is_ok_and(|waiting| waiting >= sessions) {
            return Ok(());
        }
        if start.elapsed() >= DEADLINE {
            return Err(TestkitError::NotQueued { waiting, sessions });
        }
        tokio::time::sleep(AGAIN).await;
    }
}
