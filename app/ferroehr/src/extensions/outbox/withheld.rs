// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The clinical events a reader was not served, and their second delivery
//! once it may read them (#8334).
//!
//! A reader acknowledges past what a read left out, so without a memory it
//! would miss those versions for good and take its copy for whole. A read
//! records what it left out, and the next reads judge those events again as
//! they judge any other: an EHR whose legal mark was lifted, a directive that
//! was changed or ended, an access policy the reader now meets. An event the
//! reader may read is written again as a new row for that reader alone, so it
//! arrives in `seq` order and is acknowledged like any other. Nothing in the
//! feed tells of a mark or a denial while it stands. No openEHR spec governs
//! eventing: our own design.

use std::collections::BTreeSet;

use serde_json::{Map, Value};
use sqlx::types::Json;

use super::{FeedEvent, OutboxError};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;

/// How many withheld events one read judges again. A reader with more of them
/// has the rest judged on its next reads, in turn.
const AGAIN: i64 = 100;

/// One withheld event: its first `seq`, its envelope, its EHR and its
/// contribution.
type WithheldRow = (i64, Json<Map<String, Value>>, uuid::Uuid, uuid::Uuid);

impl FerroEhrService {
    /// The events of `page` the running request's caller may read, in their
    /// order; what is left out is recorded for `reader` before the page is
    /// answered, so the reader can acknowledge past it without losing it.
    ///
    /// # Errors
    /// As [`Self::publishable`], and a database failure of the record.
    pub(super) async fn served_of(
        &self,
        reader: &str,
        page: Vec<FeedEvent>,
    ) -> Result<Vec<FeedEvent>, ServiceError> {
        if page.is_empty() {
            return Ok(page);
        }
        let read: Vec<i64> = page.iter().map(|event| event.seq).collect();
        let served = self.publishable(page).await?;
        let kept: BTreeSet<i64> = served.iter().map(|event| event.seq).collect();
        let (kept, left_out): (Vec<i64>, Vec<i64>) =
            read.into_iter().partition(|seq| kept.contains(seq));
        // NOTE: our own design (#8334), one statement: an event served now is withheld no longer.
        sqlx::query(
            "WITH served AS ( \
                 DELETE FROM event_outbox_withheld WHERE reader = $1 AND seq = ANY($2)) \
             INSERT INTO event_outbox_withheld (reader, seq, contribution_id, ehr_id, envelope) \
             SELECT $1, o.seq, o.contribution_id, o.ehr_id, o.envelope FROM event_outbox o \
             WHERE o.seq = ANY($3) AND o.contribution_id IS NOT NULL AND o.ehr_id IS NOT NULL \
             ON CONFLICT DO NOTHING",
        )
        .bind(reader)
        .bind(&kept)
        .bind(&left_out)
        .execute(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(served)
    }

    /// Writes again, for `reader` alone, the events it was not served before
    /// and may read now; whether it wrote any. Only events its cursor has passed are judged: an
    /// earlier one is still in its place.
    ///
    /// # Errors
    /// As [`Self::publishable`], and a database failure.
    pub(super) async fn write_withheld_again(&self, reader: &str) -> Result<bool, ServiceError> {
        let after = self.outbox_registered.withheld_after(reader);
        let mut events = self.withheld(reader, after).await?;
        if events.is_empty() && after > 0 {
            events = self.withheld(reader, 0).await?;
        }
        let whole = i64::try_from(events.len()).is_ok_and(|read| read < AGAIN);
        let last = events.last().map_or(0, |event| event.seq);
        self.outbox_registered
            .set_withheld_after(reader, if whole { 0 } else { last });
        if events.is_empty() {
            return Ok(false);
        }
        let admitted: Vec<i64> = self
            .publishable(events)
            .await?
            .iter()
            .map(|event| event.seq)
            .collect();
        if admitted.is_empty() {
            return Ok(false);
        }
        // The row takes its `seq` under the lock every outbox insert holds, and
        // counts its retention from now: the event was served to nobody before.
        let written = sqlx::query(
            "WITH gate AS (SELECT pg_advisory_xact_lock_shared( \
                 hashtext(current_schema() || '.event_outbox'), 0)), \
             again AS ( \
                 DELETE FROM event_outbox_withheld w USING gate \
                 WHERE w.reader = $1 AND w.seq = ANY($2) \
                 RETURNING w.seq, w.contribution_id, w.ehr_id, w.envelope) \
             INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at, reader) \
             SELECT contribution_id, ehr_id, envelope, now(), $1 FROM again ORDER BY seq",
        )
        .bind(reader)
        .bind(&admitted)
        .execute(&mut *acquire(&self.pool).await?)
        .await?
        .rows_affected();
        tracing::info!(
            reader,
            written,
            "events a reader was not served before are written again for it"
        );
        Ok(written > 0)
    }

    /// Up to [`AGAIN`] events withheld from `reader` after `after` that its
    /// cursor has passed, of EHRs that carry no legal mark, in `seq` order.
    async fn withheld(&self, reader: &str, after: i64) -> Result<Vec<FeedEvent>, OutboxError> {
        let rows: Vec<WithheldRow> = sqlx::query_as(
            "SELECT w.seq, w.envelope, w.ehr_id, w.contribution_id \
             FROM event_outbox_withheld w \
             JOIN event_outbox_reader r ON r.reader = w.reader AND r.last_seq >= w.seq \
             JOIN ehr e ON e.id = w.ehr_id AND e.restricted_at IS NULL \
                 AND (e.research_objected_at IS NULL OR e.research_objection_ground IS NOT NULL) \
             WHERE w.reader = $1 AND w.seq > $2 ORDER BY w.seq LIMIT $3",
        )
        .bind(reader)
        .bind(after)
        .bind(AGAIN)
        .fetch_all(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(seq, Json(envelope), ehr_id, contribution_id)| FeedEvent {
                seq,
                envelope,
                ehr_id: Some(EhrId(ehr_id)),
                contribution_id: Some(contribution_id),
                marked: false,
            })
            .collect())
    }
}
