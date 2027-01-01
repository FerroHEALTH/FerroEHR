// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHRs a query request names (`ehr_id`, `openehr-ehr-id`): that each exists, and what
//! the caller is told of the whole record of a single one. No openEHR spec governs what is
//! told: our own design (#8896).

use crate::access_eval::condition::current;
use crate::access_eval::procedure::Outcome;
use crate::aql::sql::EhrScopeKind;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::ehr::access_judge::unresolved;
use crate::service::ehr::doubt::told;
use crate::service::query::request::AqlQueryRequest;
use crate::storage::ehr_repo::{RecordNotices, named_ehr};

use super::execute::Failure;

/// The refusal of a query that names the EHR `missing`, which does not exist for its caller.
fn no_such_ehr(missing: EhrId) -> Failure {
    Failure::analysis(ServiceError::not_found(
        Missing::Ehr,
        format!("no EHR with id {missing}"),
    ))
}

impl FerroEhrService {
    /// Check that every EHR the request scopes exists. An empty list scopes
    /// nothing (the population gate over `is_queryable` EHRs applies).
    ///
    /// # Errors
    ///
    /// [`Failure`] (all labelled `analysis_error`) on a database fault during
    /// the existence check (exception), or a listed EHR that does not exist
    /// (`ehr_id_does_not_exist`).
    pub(super) async fn check_ehr_ids(&self, ids: &[EhrId]) -> Result<(), Failure> {
        if ids.is_empty() {
            return Ok(());
        }
        // Verify existence in one round-trip and report the first absent id, as
        // a set: a cohort names 100 000 EHRs and a probe per id is quadratic (#3159).
        let present = self.visible_ehr_ids(ids).await.map_err(Failure::analysis)?;
        ids.iter()
            .find(|id| !present.contains(&id.0))
            .map_or(Ok(()), |missing| Err(no_such_ehr(*missing)))
    }

    /// Checks that every EHR `request` scopes exists, and answers what the caller is told of
    /// the whole record of the one it names, read with that check; `None` for several EHRs or
    /// none, and when nothing holds.
    ///
    /// # Errors
    /// As [`Self::check_ehr_ids`].
    pub(super) async fn check_request_ehrs(
        &self,
        request: &AqlQueryRequest,
    ) -> Result<Option<Box<RecordNotices>>, Failure> {
        if let (EhrScopeKind::Named, [named]) = (request.ehr_scope_kind, &*request.ehr_ids) {
            let notices = Box::pin(self.named_ehr_notices(*named))
                .await
                .map_err(Failure::analysis)?
                .ok_or_else(|| no_such_ehr(*named))?;
            return Ok((notices != RecordNotices::default()).then(|| Box::new(notices)));
        }
        self.check_ehr_ids(&request.ehr_ids).await?;
        Ok(None)
    }

    /// What the running request is told of the whole record of the EHR `ehr_id` a query names,
    /// as the answer that opens the record tells it; `None` when the EHR reads as absent.
    ///
    /// Nobody is told of a record they may not open: one that is refused, and one under a
    /// restriction of processing. The caller is judged on the settings the store holds. No
    /// openEHR spec governs it: our own design (#8896).
    ///
    /// # Errors
    /// As [`Self::check_ehr_ids`].
    async fn named_ehr_notices(
        &self,
        ehr_id: EhrId,
    ) -> Result<Option<RecordNotices>, ServiceError> {
        let read = named_ehr(&self.pool, ehr_id).await.map_err(unresolved)?;
        let Some(read) = read else {
            return Ok(None);
        };
        if let Some(access) = current() {
            self.ehr_verdict(&access, ehr_id).await?;
            // NOTE: our own design (#5589), this also names the subject of that row to the access
            // record, which an answer with no row would take from an earlier one.
            self.ehr_verdict_at(&access, ehr_id, &read.access_revision)
                .await?;
        }
        let answer = self.answer_on(ehr_id).await?;
        if matches!(answer, Outcome::Absent(_)) {
            return Ok(None);
        }
        Ok(Some(if answer == Outcome::Admit && !read.restricted {
            told(ehr_id, read.notices)
        } else {
            RecordNotices::default()
        }))
    }
}
