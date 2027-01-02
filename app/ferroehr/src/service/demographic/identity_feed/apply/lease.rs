// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lease under which one replica works a message in (#8872).
//!
//! A server that stops leaves its message to the others once the lease runs out. One that
//! was only slow may find that another took the message and even took it apart, so it
//! refuses, parts or gives up a message only while the lease is its own. It renews the
//! lease while it asks the Registry, or a slow Registry would have two servers take a
//! message from each other for ever. No specification governs this: our own design.

use std::pin::pin;
use std::time::Duration;

use sqlx::PgConnection;
use uuid::Uuid;

use super::super::holders::Holders;
use super::super::receive::Origin;
use super::super::{FeedEvent, FeedSender};
use super::{ApplyError, Claimed};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// How long a claim holds a message before another replica may take it.
const LEASE_SECONDS: f64 = 60.0;

/// How long the lease is left as it is while the Registry is asked.
const RENEWAL: Duration = Duration::from_secs(20);

/// A `pmir_message` row as a claim reads it.
type ClaimRow = (
    String,
    i64,
    i32,
    String,
    String,
    String,
    sqlx::types::Json<Vec<FeedEvent>>,
    jiff_sqlx::Timestamp,
    Option<String>,
    Option<Uuid>,
    Option<String>,
    bool,
);

/// Runs `work` to its end, and `again` over and over beside it until then.
async fn beside<T, F: Future<Output = ()>>(
    work: impl Future<Output = T>,
    again: impl Fn() -> F,
) -> T {
    let mut work = pin!(work);
    loop {
        tokio::select! {
            biased;
            done = &mut work => return done,
            () = again() => {}
        }
    }
}

impl Claimed {
    /// Extends the lease on the message and locks its row in the transaction of `conn`.
    ///
    /// # Errors
    /// [`ApplyError::Lost`] when the message is no longer this replica's to work in.
    pub(super) async fn held(&self, conn: &mut PgConnection) -> Result<(), ApplyError> {
        let held = sqlx::query(
            "UPDATE pmir_message SET leased_until = now() + make_interval(secs => $3) \
             WHERE message_id = $1 AND state = 'received' AND leased_by = $2",
        )
        .bind(&self.message_id)
        .bind(self.replica)
        .bind(LEASE_SECONDS)
        .execute(&mut *conn)
        .await?;
        if held.rows_affected() == 0 {
            return Err(ApplyError::Lost);
        }
        Ok(())
    }
}

impl FerroEhrService {
    /// Runs `asking` and renews the lease on `message` meanwhile.
    pub(super) async fn leased<T>(&self, message: &Claimed, asking: impl Future<Output = T>) -> T {
        beside(asking, || async {
            tokio::time::sleep(RENEWAL).await;
            if let Err(error) = self.renew(message).await {
                tracing::warn!(
                    message_id = message.message_id,
                    error = %crate::error::ErrorChain::new(&error),
                    "the lease on an ITI-93 message could not be renewed"
                );
            }
        })
        .await
    }

    /// Renews the lease on `message`.
    async fn renew(&self, message: &Claimed) -> Result<(), ApplyError> {
        let mut conn = acquire(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        message.held(&mut conn).await
    }

    /// Takes the lease on the oldest message still to apply.
    pub(super) async fn claim(&self, replica: Uuid) -> Result<Option<Claimed>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let row: Option<ClaimRow> = sqlx::query_as(
            "UPDATE pmir_message m SET leased_by = $1, \
                     leased_until = now() + make_interval(secs => $2) \
                 WHERE m.message_id = (SELECT message_id FROM pmir_message \
                     WHERE state = 'received' ORDER BY sequence, part LIMIT 1) \
                   AND m.state = 'received' \
                   AND (m.leased_until IS NULL OR m.leased_until < now() OR m.leased_by = $1) \
                 RETURNING m.message_id, m.sequence, m.attempts, m.origin, m.issuer, m.client_id, m.events, \
                   now(), m.reason, m.approves, m.approved_digest, \
                   EXISTS (SELECT 1 FROM pmir_message p \
                     WHERE p.sequence = m.sequence AND p.part <> m.part)",
        )
        .bind(replica)
        .bind(LEASE_SECONDS)
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(row.map(
            |(
                message_id,
                sequence,
                attempts,
                origin,
                issuer,
                client_id,
                events,
                at,
                before,
                approves,
                digest,
                is_part,
            )| {
                Claimed {
                    approves: approves.zip(digest),
                    is_part,
                    message_id,
                    replica,
                    sequence,
                    attempts,
                    before,
                    read_back: origin == Origin::ReadBack.code(),
                    sender: FeedSender { issuer, client_id },
                    events: events.0,
                    holders: Holders::default(),
                    at,
                }
            },
        ))
    }

    /// Gives up the lease on `message`, so any replica takes it again.
    pub(super) async fn release(&self, message: &Claimed) -> Result<(), ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        sqlx::query(
            "UPDATE pmir_message SET leased_by = NULL, leased_until = NULL \
             WHERE message_id = $1 AND leased_by = $2",
        )
        .bind(&message.message_id)
        .bind(message.replica)
        .execute(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::beside;

    #[tokio::test]
    async fn the_lease_is_renewed_until_the_work_ends() {
        let renewed = Cell::new(0);
        let work = async {
            while renewed.get() < 3 {
                tokio::task::yield_now().await;
            }
            "done"
        };
        let done = beside(work, || async {
            tokio::task::yield_now().await;
            renewed.set(renewed.get() + 1);
        });
        assert_eq!(done.await, "done");
        assert_eq!(renewed.get(), 3, "and no more once it ended");
    }
}
