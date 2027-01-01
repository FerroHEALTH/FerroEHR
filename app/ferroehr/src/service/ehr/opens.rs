// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a caller may read a document another answer would name (#8907). No openEHR spec
//! governs it: our own design.

use crate::access_eval::condition::RequestAccess;
use crate::access_eval::procedure::Outcome;
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::storage::access_delay::is_withheld;
use crate::storage::marks::is_restricted;
use crate::system_log::access_context::{access_delay_enforced, access_delay_enforced_on};

impl FerroEhrService {
    /// Whether a read of the document `vo_id` by the caller of `access` would be answered,
    /// judged on the settings the store holds: `covers` says whether their credential reaches
    /// its template.
    ///
    /// It is not while the processing of the document or of its whole EHR is restricted, nor
    /// for the patient while the document is held from them.
    ///
    /// # Errors
    /// As [`Self::ehr_verdict`].
    pub async fn document_opens_to(
        &self,
        access: &RequestAccess,
        vo_id: VoId,
        covers: impl FnOnce(Option<&str>) -> bool + Send,
    ) -> Result<bool, ServiceError> {
        let facts = self.object_access_facts(&[vo_id]).await?;
        let [held] = facts.as_slice() else {
            return Ok(false);
        };
        let Some(ehr_id) = held.ehr_id.filter(|_| covers(held.template.as_deref())) else {
            return Ok(false);
        };
        {
            let mut conn = crate::db::acquire::acquire(&self.pool).await?;
            let delayed = access_delay_enforced() || access_delay_enforced_on(ehr_id);
            if is_restricted(&mut conn, vo_id).await?
                || (delayed && is_withheld(&mut conn, vo_id).await?)
            {
                return Ok(false);
            }
        }
        self.ehr_verdict(access, ehr_id).await?;
        let verdict = self.ehr_verdict_at(access, ehr_id, &held.revision).await?;
        Ok(verdict.answer(&held.item()).outcome == Outcome::Admit)
    }
}
