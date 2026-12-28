// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement of an AQL query over the access log (#5130), whose rows are
//! read as records. No openEHR spec governs the access log: our own design.

use crate::db::acquire::acquire;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

use super::store::{AccessLogError, AccessLogStore, stored};

/// The `ACCESSED_ITEM.rm_type` of an entry that records a read of the access
/// log itself (rule 4 of the draft's recording rules).
pub const LOG_RECORD: &str = "ACCESS_LOG_RECORD";

impl AccessLogStore {
    /// The records the statement `sql`, bound to `values`, selects with the
    /// record columns, each with the values of its
    /// `places` columns, in its order: the statement an AQL query over
    /// the access log runs (`crate::aql::access_log::sql`).
    ///
    /// # Errors
    /// The store errors when the statement fails, and
    /// [`AccessLogError::Unreadable`] when a stored record does not read.
    pub async fn select(
        &self,
        sql: String,
        values: sea_query_sqlx::SqlxValues,
        places: &[String],
    ) -> Result<Vec<(AccessLogRecord, Vec<Option<i64>>)>, AccessLogError> {
        let rows = sqlx::query_with(sqlx::AssertSqlSafe(sql), values)
            .persistent(false)
            .fetch_all(&mut *acquire(self.pool()).await?)
            .await?;
        rows.iter()
            .map(|row| {
                let places = places
                    .iter()
                    .map(|name| sqlx::Row::try_get(row, name.as_str()))
                    .collect::<Result<Vec<Option<i64>>, sqlx::Error>>()?;
                Ok((stored(row)?, places))
            })
            .collect()
    }
}
