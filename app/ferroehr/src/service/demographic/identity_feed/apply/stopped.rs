// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit of the identity feed that the database refused (#8866).
//!
//! A client and the feed can write the `PERSON` of one pseudonym at the same moment, and
//! the database lets one through. The message is worked in again and finds that
//! `PERSON`. A value the database does not take is refused each time. Either is tried at
//! most [`LIMIT`] times, so one patient whose change never commits is refused and the feed
//! goes on. The class of the error stays in the row. No specification governs this: our
//! own design.

use super::Claimed;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// How many commits the database refuses before the message is refused.
pub(in super::super) const LIMIT: i32 = 5;

/// The SQLSTATE of `error` when the database refused the commit for what it writes or for a
/// concurrent one: a data exception (class 22), an integrity violation (class 23), a
/// serialization failure or a deadlock (`PostgreSQL` 18 docs, Appendix A). Any other error
/// says nothing of the message.
pub(super) fn sqlstate(error: &ServiceError) -> Option<String> {
    let driver = match error {
        ServiceError::Storage(StorageError::Database(driver)) | ServiceError::Database(driver) => {
            driver
        }
        ServiceError::Conflict(refusal) => {
            std::error::Error::source(refusal)?.downcast_ref::<sqlx::Error>()?
        }
        _ => return None,
    };
    let code = driver.as_database_error()?.code()?;
    let of_the_message = code.starts_with("22") || code.starts_with("23");
    (of_the_message || matches!(&*code, "40001" | "40P01")).then(|| code.into_owned())
}

impl FerroEhrService {
    /// Counts that the database refused the commit of `message` with `sqlstate` and returns
    /// whether it was the last try; before that one, gives up the lease.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn count_stopped(
        &self,
        message: &Claimed,
        sqlstate: &str,
    ) -> Result<bool, ServiceError> {
        let message_id = message.message_id.as_str();
        let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
        let stopped: Option<i32> = sqlx::query_scalar(
            "UPDATE pmir_message SET stopped = stopped + 1, sqlstate = $2, \
               leased_by = CASE WHEN stopped + 1 >= $4 THEN leased_by END, \
               leased_until = CASE WHEN stopped + 1 >= $4 THEN leased_until END \
             WHERE message_id = $1 AND state = 'received' AND leased_by = $3 RETURNING stopped",
        )
        .bind(message_id)
        .bind(sqlstate)
        .bind(message.replica)
        .bind(LIMIT)
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        tracing::warn!(
            message_id,
            sqlstate,
            stopped,
            "the database refused the commit of an ITI-93 message"
        );
        Ok(stopped.is_some_and(|stopped| stopped >= LIMIT))
    }
}
