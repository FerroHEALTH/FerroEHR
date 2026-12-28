// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the records of this store say of a restore: how far the backup
//! reaches, and which withdrawals an operator settled since (no specification
//! governs it: our own design, #8361).

use std::collections::BTreeMap;

use super::AuditStore;
use crate::db::acquire::acquire;
use crate::service::admin::recovery::Standing;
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

    /// The withdrawals done again or closed on this store, by the name of the
    /// act, which opens the object of their records.
    ///
    /// # Errors
    /// [`StorageError::Database`] on a driver failure.
    pub(crate) async fn settled_withdrawals(
        &self,
    ) -> Result<BTreeMap<String, Standing>, StorageError> {
        let rows: Vec<(String, bool)> = sqlx::query_as(
            "SELECT split_part(resource_id, ':', 1), operation = 'admin_recovery_close' \
               FROM audit.audit_event \
              WHERE operation IN ('admin_recovery_replay', 'admin_recovery_close') \
                AND outcome = 0 AND resource_id IS NOT NULL \
              ORDER BY recorded_at",
        )
        .fetch_all(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(act, closed)| {
                let standing = if closed {
                    Standing::Closed
                } else {
                    Standing::AlreadyDone
                };
                (act, standing)
            })
            .collect())
    }
}
