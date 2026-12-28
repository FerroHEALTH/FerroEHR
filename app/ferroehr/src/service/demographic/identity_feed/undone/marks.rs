// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mark on the records of an undone merge that waits for a person (#8421).
//!
//! It stands on the `ehr` row in the clinical store, by the merge's id and no
//! person's, so the statement that opens a record tells it. The review stays in the
//! party store and decides: a mark follows it. No specification governs it: our own
//! design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{Review, Row, State, Untold};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::undone_merge::{mark, marked, unmark};

impl FerroEhrService {
    /// Marks the records of every undone merge that waits for a person, so whoever
    /// opens one is told, and takes away what a decision left behind. Every start
    /// calls it, since a store of an earlier release holds no mark (#8421).
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub async fn mark_undone_merges(&self) -> Result<(), ServiceError> {
        self.mark_waiting(None).await?;
        self.settle_marks().await
    }

    /// Marks the records of the merges the applied message `message_id` undid.
    ///
    /// The records are in the clinical store, so this follows the commit of the
    /// undoing. A failure leaves the merge without a review, and the next look at
    /// those marks its records.
    pub(in crate::service::demographic::identity_feed) async fn mark_undone_by(
        &self,
        message_id: &str,
    ) {
        if let Err(error) = self.mark_waiting(Some(message_id)).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the records of an undone merge could not be marked; they are looked into again"
            );
        }
    }

    /// Marks the records of the undone merges that wait for a person: those the
    /// message `undoing` undid, or all of them.
    async fn mark_waiting(&self, undoing: Option<&str>) -> Result<(), ServiceError> {
        for row in &self.waiting(undoing).await? {
            self.mark_records(row).await?;
        }
        Ok(())
    }

    /// Marks each record of the two persons of `row` as waiting for a decision.
    pub(super) async fn mark_records(&self, row: &Row) -> Result<(), ServiceError> {
        let (sides, _) = self.sides_of(row).await?;
        let ehrs: Vec<EhrId> = sides.into_keys().collect();
        let since = row.stood_until.to_jiff();
        mark(&mut *acquire(&self.pool).await?, row.id, &ehrs, since).await?;
        Ok(())
    }

    /// Takes away the marks nobody can decide on any more: of a review that was
    /// closed while the clinical store did not answer, and of a merge the party
    /// store does not hold, as after a restore of one of the two.
    pub(super) async fn settle_marks(&self) -> Result<(), ServiceError> {
        let marked = marked(&mut *acquire(&self.pool).await?).await?;
        if marked.is_empty() {
            return Ok(());
        }
        let waiting: Vec<Uuid> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_scalar(
                "SELECT id FROM pmir_merge \
                 WHERE id = ANY($1) AND review IS DISTINCT FROM 'closed'",
            )
            .bind(&marked)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?
        };
        let settled: Vec<Uuid> = marked
            .into_iter()
            .filter(|merge| !waiting.contains(merge))
            .collect();
        if !settled.is_empty() {
            unmark(&mut *acquire(&self.pool).await?, &settled).await?;
        }
        Ok(())
    }

    /// Keeps whether `review` still waits for a person, and takes the mark off its
    /// records when it does not.
    pub(super) async fn keep_review(&self, review: &Review) -> Result<(), ServiceError> {
        let open = match review.state {
            _ if review.closed.is_some() => false,
            State::Open | State::CannotTell => true,
            State::Decided | State::NothingWritten => {
                review.truncated || review.cannot_tell.contains(&Untold::RecordNotShown)
            }
        };
        let mut conn = acquire(&self.demographic_pool).await?;
        set_review(
            &mut conn,
            review.merge.id,
            if open { "open" } else { "closed" },
        )
        .await?;
        drop(conn);
        if !open {
            unmark(&mut *acquire(&self.pool).await?, &[review.merge.id]).await?;
        }
        Ok(())
    }
}

/// Sets where the review of the merge `id` stands.
async fn set_review(conn: &mut PgConnection, id: Uuid, stands: &str) -> Result<(), StorageError> {
    sqlx::query("UPDATE pmir_merge SET review = $2, review_seen_at = now() WHERE id = $1")
        .bind(id)
        .bind(stands)
        .execute(&mut *conn)
        .await?;
    Ok(())
}
