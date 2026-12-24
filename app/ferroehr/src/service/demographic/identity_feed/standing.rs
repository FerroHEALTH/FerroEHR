// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the feed is whole (#8342): since when it may miss changes, and how
//! far the reading back that makes up for it is.
//!
//! Neither ITI-93 nor ITI-94 numbers a message (PMIR 1.6.0 §2:3.93, §2:3.94), so
//! a gap cannot be seen in what arrives. It is assumed instead: from the last
//! check that found the feed active, whenever a check finds it stopped, finds
//! no subscription, or comes too late to know. It is closed only once every tied
//! patient has been read back ([`super::read_back`]). The row is one per
//! deployment, so each replica and a restart see the same. No specification
//! governs it: our own design.

use ihe_iti::pmir::subscription::SubscriptionStatus;
use serde::Serialize;
use sqlx::PgConnection;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// Whether the feed is whole, as the store holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// Since when the feed may miss changes, while it is stopped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_since: Option<jiff::Timestamp>,
    /// Whether the Registry states that it goes on where it stopped.
    pub resumes: bool,
    /// When the reading back under way began.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading_since: Option<jiff::Timestamp>,
    /// How many tied patients it has read.
    pub patients_read: i64,
    /// How many there were when it began.
    pub patients_total: i64,
    /// From when the feed may have missed changes the last time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind_from: Option<jiff::Timestamp>,
    /// When every tied patient had been read back after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind_until: Option<jiff::Timestamp>,
}

impl Standing {
    /// Since when the feed may miss changes; `None` while it is whole.
    #[must_use]
    pub fn behind_since(&self) -> Option<jiff::Timestamp> {
        match (self.stopped_since, self.reading_since) {
            (None, None) => None,
            (stopped, None) => stopped,
            (stopped, Some(_)) => self.behind_from.or(stopped),
        }
    }
}

/// A `pmir_feed` row as [`FerroEhrService::pmir_standing`] reads it.
type StandingRow = (
    Option<jiff_sqlx::Timestamp>,
    bool,
    Option<jiff_sqlx::Timestamp>,
    i64,
    i64,
    Option<jiff_sqlx::Timestamp>,
    Option<jiff_sqlx::Timestamp>,
);

/// What a check of the subscription learned of the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Checked {
    /// The status of the subscription, `Requested` for one just created.
    pub(super) status: SubscriptionStatus,
    /// Whether the Registry states that it goes on where it stopped.
    pub(super) resumes: bool,
    /// Whether changes may have been missed since the check before, whatever the
    /// status is now.
    pub(super) gap: bool,
    /// When the check before found the subscription.
    pub(super) before: Option<jiff_sqlx::Timestamp>,
}

/// Records what `checked` says on `tx`: a feed that is not active, or that may
/// have missed something, is stopped since the check before; one that is active
/// after it begins to read the tied patients back.
///
/// A deployment with no row yet begins so too: what its feed missed before this
/// was kept is not known.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn record(tx: &mut PgConnection, checked: Checked) -> Result<(), StorageError> {
    sqlx::query("INSERT INTO pmir_feed (stopped_since) VALUES (now()) ON CONFLICT DO NOTHING")
        .execute(&mut *tx)
        .await?;
    let stopped = matches!(
        checked.status,
        SubscriptionStatus::Error | SubscriptionStatus::Off
    );
    sqlx::query(
        "UPDATE pmir_feed SET resumes = $1, stopped_since = \
           CASE WHEN $2 THEN COALESCE(stopped_since, $3, now()) ELSE stopped_since END",
    )
    .bind(checked.resumes)
    .bind(stopped || checked.gap)
    .bind(checked.before)
    .execute(&mut *tx)
    .await?;
    if checked.status == SubscriptionStatus::Active {
        begin(tx).await?;
    }
    Ok(())
}

/// Begins to read every tied patient back when the feed was stopped; one already
/// under way begins again, still behind from where it was.
async fn begin(tx: &mut PgConnection) -> Result<(), StorageError> {
    let begun = sqlx::query(
        "UPDATE pmir_feed SET reading_since = now(), read_through = NULL, patients_read = 0, \
           patients_total = (SELECT count(*) FROM pmir_identity \
                             WHERE person_id IS NOT NULL OR merged_into IS NOT NULL), \
           unanswered = '{}', behind_until = NULL, stopped_since = NULL, \
           behind_from = CASE WHEN reading_since IS NULL THEN stopped_since \
                              ELSE LEAST(behind_from, stopped_since) END \
         WHERE stopped_since IS NOT NULL",
    )
    .execute(&mut *tx)
    .await?;
    if begun.rows_affected() > 0 {
        tracing::warn!(
            "the PMIR feed may have missed changes: every tied patient is read back from the \
             Registry"
        );
    }
    Ok(())
}

/// Has the next check that finds the feed active read every tied patient back.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn read_again(tx: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query("UPDATE pmir_feed SET stopped_since = COALESCE(stopped_since, now())")
        .execute(&mut *tx)
        .await?;
    Ok(())
}

impl FerroEhrService {
    /// Whether the feed is whole, and records the gauges that say so; `None`
    /// before the first check of the subscription.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn pmir_standing(&self) -> Result<Option<Standing>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let row: Option<StandingRow> = sqlx::query_as(
            "SELECT stopped_since, resumes, reading_since, patients_read, patients_total, \
                    behind_from, behind_until FROM pmir_feed",
        )
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        let standing = row.map(
            |(stopped, resumes, reading, patients_read, patients_total, from, until)| Standing {
                stopped_since: stopped.map(jiff_sqlx::Timestamp::to_jiff),
                resumes,
                reading_since: reading.map(jiff_sqlx::Timestamp::to_jiff),
                patients_read,
                patients_total,
                behind_from: from.map(jiff_sqlx::Timestamp::to_jiff),
                behind_until: until.map(jiff_sqlx::Timestamp::to_jiff),
            },
        );
        let behind = standing
            .as_ref()
            .and_then(Standing::behind_since)
            .map_or(0, |since| {
                jiff::Timestamp::now()
                    .as_second()
                    .saturating_sub(since.as_second())
            });
        crate::telemetry::metrics::metrics()
            .pmir_feed_behind_seconds
            .record(u64::try_from(behind).unwrap_or_default(), &[]);
        Ok(standing)
    }
}
