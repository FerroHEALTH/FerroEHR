// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The turn of one database's schema preparation, a session advisory lock
//! (<https://www.postgresql.org/docs/18/explicit-locking.html#ADVISORY-LOCKS>).
//!
//! Replicas that boot together prepare one at a time, and the later ones find
//! every set applied. No openEHR spec governs this: our own design.

use std::time::Duration;

use sqlx::PgConnection;
use tokio::time::Instant;

use super::DbError;

/// Asks for the session advisory lock the whole preparation of one database
/// holds.
///
/// It is asked for again and again and never waited for: a statement that waits
/// holds a snapshot, a concurrent index build waits for every older snapshot, and
/// the two replicas would stand in a deadlock (PostgreSQL 18, "Building Indexes
/// Concurrently").
pub(super) const PREPARATION_LOCK: &str =
    "SELECT pg_try_advisory_lock(hashtext('ferroehr:schema-preparation'))";

/// The backend that holds [`PREPARATION_LOCK`].
///
/// `pg_locks` shows a `bigint` key as its high half in `classid` and its low
/// half in `objid`, with an `objsubid` of 1 (PostgreSQL 18, `pg_locks`).
const HOLDER: &str = "SELECT pid FROM pg_locks \
     WHERE locktype = 'advisory' AND granted AND objsubid = 1 \
       AND database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
       AND (classid::bigint << 32) | objid::bigint \
           = hashtext('ferroehr:schema-preparation')::bigint";

/// How long a preparation waits for its turn: longer than the other one takes on
/// a large store, and a start after it waits again.
pub const TURN: Duration = Duration::from_mins(30);

/// The pause between two asks.
const PAUSE: Duration = Duration::from_millis(250);

/// How often a preparation that waits says so.
const TELL: Duration = Duration::from_mins(1);

/// Another session held the turn for as long as this one waits.
#[derive(Debug, thiserror::Error)]
#[error(
    "another session prepares this database{}, and its turn did not end in {:?}. Nothing was \
     applied. When no other FerroEHR prepares the schema, end that session \
     (`pg_terminate_backend`), then start again",
    .holder.map_or_default(|pid| format!(" (process id {pid})")),
    .waited
)]
pub struct TurnHeld {
    /// The backend that holds the turn; `None` when it had just let go.
    pub holder: Option<i32>,
    /// How long this preparation waited.
    pub waited: Duration,
}

/// Takes the turn on `conn`, which holds it until the session ends, and gives up
/// `limit` after the first ask.
///
/// # Errors
/// [`DbError::TurnHeld`] when another session holds it past `limit`, and
/// [`DbError::Sqlx`] when a statement fails.
pub(super) async fn take(conn: &mut PgConnection, limit: Duration) -> Result<(), DbError> {
    let first = Instant::now();
    let mut told: Option<Instant> = None;
    while !sqlx::query_scalar::<_, bool>(PREPARATION_LOCK)
        .fetch_one(&mut *conn)
        .await?
    {
        let spent = first.elapsed() >= limit;
        if spent || told.is_none_or(|at| at.elapsed() >= TELL) {
            let holder: Option<i32> = sqlx::query_scalar(HOLDER)
                .fetch_optional(&mut *conn)
                .await?;
            if spent {
                return Err(TurnHeld {
                    holder,
                    waited: limit,
                }
                .into());
            }
            tracing::warn!(
                holder,
                "another session prepares this database: this one waits for its turn"
            );
            told = Some(Instant::now());
        }
        tokio::time::sleep(PAUSE).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::Connection as _;

    use super::{TurnHeld, take};
    use crate::db::DbError;

    /// A turn that does not end is a refusal that names who holds it, and the
    /// turn is free again when that session ends.
    #[tokio::test]
    async fn a_turn_that_does_not_end_is_refused_with_its_holder() {
        let db = testkit::empty_db().await.expect("testkit database");
        let mut holding = sqlx::PgConnection::connect(db.url())
            .await
            .expect("a session");
        take(&mut holding, Duration::ZERO)
            .await
            .expect("a free turn");
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut holding)
            .await
            .expect("the holder's pid");

        let mut next = sqlx::PgConnection::connect(db.url())
            .await
            .expect("a session");
        let refused = take(&mut next, Duration::ZERO)
            .await
            .expect_err("the turn is taken");
        assert!(
            matches!(refused, DbError::TurnHeld(TurnHeld { holder, .. }) if holder == Some(pid)),
            "{refused}"
        );
        assert!(refused.to_string().contains(&pid.to_string()), "{refused}");

        holding.close().await.expect("the holder ends");
        take(&mut next, Duration::from_mins(1))
            .await
            .expect("the turn is free");
    }
}
