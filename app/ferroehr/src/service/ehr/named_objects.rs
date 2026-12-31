// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the objects a request names its caller does not read.
//!
//! A directory names objects by reference and a document names images other documents
//! hold. The answer rests on the verdict the request took on the EHR when it began. Where
//! the settings of the EHR were changed since, neither the old ones nor the new ones judge
//! the whole request, so it is refused as one to send again (`503`) and stores nothing.
//! No openEHR spec governs this: our own design (#8838).

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_facts::{Unread, unread_objects};
use crate::storage::ehr_repo::Restriction;

/// Refuses a write into `ehr_id` that `found`, what it commits under, judges by other
/// settings than the request judged the EHR on. Asked before the verdict of the request
/// says whether anything is hidden: one of an EHR that was open says no.
///
/// # Errors
/// `access-refreshing`.
pub(in crate::service) fn ensure_settings_held(
    ehr_id: EhrId,
    found: &Restriction,
) -> Result<(), ServiceError> {
    match found {
        Some((_, seen)) if crate::access_eval::condition::stale(ehr_id, seen) => {
            Err(ServiceError::access_refreshing())
        }
        _ => Ok(()),
    }
}

impl FerroEhrService {
    /// The objects among `vo_ids` the running request is not served
    /// ([`unread_objects`]), read on `conn`.
    ///
    /// # Errors
    /// `access-refreshing` when the settings of an EHR moved since the request judged
    /// it, and a database failure.
    pub(in crate::service) async fn unread_of(
        &self,
        conn: &mut PgConnection,
        vo_ids: &[VoId],
    ) -> Result<Unread, ServiceError> {
        unread_objects(conn, vo_ids)
            .await?
            .ok_or_else(ServiceError::access_refreshing)
    }
}
