// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit of the identity feed that a concurrent one stopped (#8866).
//!
//! A client registers a patient while the feed announces them, and both write the
//! `PERSON` of one pseudonym. The database lets one through. The message is worked in
//! again and finds that `PERSON`, at most [`LIMIT`] times, so one that never commits is
//! refused and the feed goes on. The class of the error stays in the row. No
//! specification governs this: our own design.

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// How many stopped commits refuse a message.
pub(super) const LIMIT: i32 = 5;

/// The SQLSTATE of `error` when a concurrent commit stopped this one: a unique violation, a
/// serialization failure or a deadlock (`PostgreSQL` 18 docs, Appendix A).
pub(super) fn sqlstate(error: &ServiceError) -> Option<&'static str> {
    let driver = match error {
        ServiceError::Storage(StorageError::Database(driver)) | ServiceError::Database(driver) => {
            driver
        }
        ServiceError::Conflict(refusal) => {
            std::error::Error::source(refusal)?.downcast_ref::<sqlx::Error>()?
        }
        _ => return None,
    };
    match &*driver.as_database_error()?.code()? {
        "23505" => Some("23505"),
        "40001" => Some("40001"),
        "40P01" => Some("40P01"),
        _ => None,
    }
}

impl FerroEhrService {
    /// Counts that a concurrent commit stopped the message `message_id` with `sqlstate`,
    /// gives up its lease, and returns whether it was the last try.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn count_stopped(
        &self,
        message_id: &str,
        sqlstate: &str,
    ) -> Result<bool, ServiceError> {
        let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
        let stopped: Option<i32> = sqlx::query_scalar(
            "UPDATE pmir_message SET stopped = stopped + 1, sqlstate = $2, leased_by = NULL, \
             leased_until = NULL WHERE message_id = $1 AND state = 'received' RETURNING stopped",
        )
        .bind(message_id)
        .bind(sqlstate)
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        tracing::warn!(
            message_id,
            sqlstate,
            stopped,
            "a concurrent commit stopped that of an ITI-93 message"
        );
        Ok(stopped.is_some_and(|stopped| stopped >= LIMIT))
    }
}
