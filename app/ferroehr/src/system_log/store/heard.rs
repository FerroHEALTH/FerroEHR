// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How far the records of this store reach, for the replay after a restore
//! (no specification governs it: our own design, #8361).

use super::AuditStore;
use crate::db::acquire::acquire;
use crate::storage::error::StorageError;

impl AuditStore {
    /// The instant of the newest record of the system log no later than
    /// `until`; `None` when it holds none.
    ///
    /// On a restored store, with `until` the last instant an external
    /// repository heard the lost server, this is where the backup ends: what
    /// the restored server wrote itself is later.
    ///
    /// # Errors
    /// [`StorageError::Database`] on a driver failure.
    pub(crate) async fn newest_record_until(
        &self,
        until: jiff::Timestamp,
    ) -> Result<Option<jiff::Timestamp>, StorageError> {
        let newest: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(
            "SELECT max(recorded_at) FROM audit.audit_event WHERE recorded_at <= $1",
        )
        .bind(jiff_sqlx::Timestamp::from(until))
        .fetch_one(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(newest.map(jiff_sqlx::Timestamp::to_jiff))
    }
}
