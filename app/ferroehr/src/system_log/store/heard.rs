// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the records of this store say of a restore: how far the backup
//! reaches, and which withdrawals an operator settled since (no specification
//! governs it: our own design, #8361).

use std::collections::BTreeMap;

use super::AuditStore;
use crate::db::acquire::acquire;
use crate::service::admin::recovery::{CLOSE, REPLAY, REPLAYED};
use crate::storage::error::StorageError;

impl AuditStore {
    /// The instant of the newest record of the system log before `lost_at`;
    /// `None` when it holds none.
    ///
    /// On a restored store this is where the backup ends: what the restored
    /// server wrote itself is later than the loss.
    ///
    /// # Errors
    /// [`StorageError::Database`] on a driver failure.
    pub(crate) async fn newest_record_before(
        &self,
        lost_at: jiff::Timestamp,
    ) -> Result<Option<jiff::Timestamp>, StorageError> {
        let newest: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(
            "SELECT max(recorded_at) FROM audit.audit_event WHERE recorded_at < $1",
        )
        .bind(jiff_sqlx::Timestamp::from(lost_at))
        .fetch_one(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(newest.map(jiff_sqlx::Timestamp::to_jiff))
    }

    /// What operators noted on withdrawals in the restore after the loss at
    /// `lost_at`: for each act by its name, the reason it was closed for, else
    /// [`REPLAYED`]. A note of another restore says nothing of this one.
    ///
    /// # Errors
    /// [`StorageError::Database`] on a driver failure.
    pub(crate) async fn withdrawal_notes(
        &self,
        lost_at: jiff::Timestamp,
    ) -> Result<BTreeMap<String, String>, StorageError> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT split_part(resource_id, ':', 1), \
                    CASE WHEN operation = $1 THEN split_part(resource_id, ':', 3) ELSE $3 END \
               FROM audit.audit_event \
              WHERE operation IN ($1, $2) AND outcome = 0 \
                AND split_part(resource_id, ':', 2) = $4 \
              ORDER BY operation = $1, recorded_at",
        )
        .bind(CLOSE)
        .bind(REPLAY)
        .bind(REPLAYED)
        .bind(lost_at.as_nanosecond().to_string())
        .fetch_all(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(rows.into_iter().collect())
    }
}
