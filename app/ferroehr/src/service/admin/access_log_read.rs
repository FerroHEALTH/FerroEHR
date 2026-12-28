// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The store every read of the access log uses.
//!
//! The log is read with AQL (`service::query::access_log`). No openEHR spec
//! governs it: our own design.

use crate::access_log::store::AccessLogStore;
use crate::error::ServiceError;
use crate::service::FerroEhrService;

/// What a failed access-log read names as the failing store.
pub(in crate::service) const LOG_STORE: &str = "the access-log store";

impl FerroEhrService {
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
