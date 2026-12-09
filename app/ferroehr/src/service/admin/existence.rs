// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The admin existence check: whether each of a list of EHR ids names an
//! EHR the store holds, one it physically deleted, or none it knows.
//!
//! A route that names an EHR answers `404` for an unknown EHR and for one the
//! caller may not read alike (EHDS Art. 8), so a downstream system that keeps
//! derived data per EHR cannot tell a deletion from a restriction. The check
//! answers the controller's privacy function from the `ehr` table and the
//! deletion register alone: no access directive is read, no restriction is
//! named, and no record content is read. No openEHR spec governs it: our own
//! design (#7367).

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::erasure;

/// What the store knows of one EHR id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Existence {
    /// The store holds the EHR, whatever its access settings.
    Exists,
    /// The store physically deleted the EHR.
    Deleted {
        /// When it was deleted.
        at: jiff::Timestamp,
        /// The request id the deletion's access records carry, `None` for a
        /// deletion outside a request.
        audit_reference: Option<String>,
    },
    /// The store holds no EHR and no deletion of that id.
    Unknown,
}

impl FerroEhrService {
    /// The existence of each of `ehr_ids`, in their order.
    ///
    /// # Errors
    /// [`ServiceError::Acquire`] when no connection can be obtained, and
    /// [`ServiceError::Storage`] when the read fails.
    pub async fn admin_ehr_existence(
        &self,
        ehr_ids: &[EhrId],
    ) -> Result<Vec<(EhrId, Existence)>, ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        let rows = erasure::existence(&mut conn, ehr_ids).await?;
        Ok(rows
            .into_iter()
            .map(|(id, live, deleted_at, request_id)| {
                let existence = match (live, deleted_at) {
                    (true, _) => Existence::Exists,
                    (false, Some(at)) => Existence::Deleted {
                        at: at.to_jiff(),
                        audit_reference: request_id,
                    },
                    (false, None) => Existence::Unknown,
                };
                (EhrId(id), existence)
            })
            .collect())
    }
}
