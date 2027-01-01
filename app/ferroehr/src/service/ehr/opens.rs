// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a caller may open a record another answer would name (#8907). No openEHR spec
//! governs it: our own design.

use crate::access_eval::condition::RequestAccess;
use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::Item;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::ehr_repo::restriction_and_revision;

impl FerroEhrService {
    /// Whether `access` admits its caller to the EHR `ehr_id` itself, judged on the settings
    /// the store holds; never while a restriction of processing covers the whole EHR.
    /// No openEHR spec governs it: our own design (#8907).
    ///
    /// # Errors
    /// As [`Self::ehr_verdict`].
    pub async fn ehr_opens_to(
        &self,
        access: &RequestAccess,
        ehr_id: EhrId,
    ) -> Result<bool, ServiceError> {
        let held = {
            let mut conn = acquire(&self.pool).await?;
            restriction_and_revision(&mut conn, ehr_id).await?
        };
        let Some((false, revision)) = held else {
            return Ok(false);
        };
        self.ehr_verdict(access, ehr_id).await?;
        let verdict = self.ehr_verdict_at(access, ehr_id, &revision).await?;
        Ok(verdict.answer(&Item::Ehr).outcome == Outcome::Admit)
    }
}
