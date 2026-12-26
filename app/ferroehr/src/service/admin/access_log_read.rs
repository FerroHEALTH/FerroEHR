// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The review of the access log (#5130) and the store every read of it uses.
//!
//! The review reads the whole log for a reviewer (EHDS Annex II 3.3); one
//! EHR's log is read with AQL (`service::query::access_log`). No openEHR spec
//! governs the access log: our own design.

use crate::access_log::search::LogQuery;
use crate::access_log::store::AccessLogStore;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

/// What a failed access-log read names as the failing store.
pub(in crate::service) const LOG_STORE: &str = "the access-log store";

impl FerroEhrService {
    /// The records of the whole access log `query` selects, newest first,
    /// for review.
    ///
    /// # Errors
    /// - `conflict` (`409`): the local audit store is off.
    /// - `exception`: the store failed.
    pub async fn access_log_search(
        &self,
        query: &LogQuery,
    ) -> Result<Vec<AccessLogRecord>, ServiceError> {
        let log = self.access_log_store()?;
        log.search(query)
            .await
            .map_err(|error| ServiceError::internal(LOG_STORE, error))
    }

    /// How many records of the whole access log `query` selects, its paging
    /// left aside, for review.
    ///
    /// # Errors
    /// - `conflict` (`409`): the local audit store is off.
    /// - `exception`: the store failed.
    pub async fn access_log_count(&self, query: &LogQuery) -> Result<i64, ServiceError> {
        let log = self.access_log_store()?;
        log.count(query)
            .await
            .map_err(|error| ServiceError::internal(LOG_STORE, error))
    }

    /// The access-log store the server appends through, or one over the
    /// audit store's pool.
    ///
    /// # Errors
    /// `conflict` when the local audit store, which holds the access log, is
    /// off.
    pub(in crate::service) fn access_log_store(&self) -> Result<AccessLogStore, ServiceError> {
        let Some(audit_store) = &self.audit_store else {
            return Err(ServiceError::conflict(
                "the local audit store is off, so this server keeps no access log",
            ));
        };
        Ok(self
            .audit
            .as_ref()
            .and_then(|sender| sender.store().access_log())
            .unwrap_or_else(|| AccessLogStore::new(audit_store.pool.clone())))
    }
}
