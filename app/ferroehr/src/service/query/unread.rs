// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusal of a query of which its caller's `composition-` scopes admit no
//! row (SMART on openEHR `master08-scopes.adoc` §Resource Scopes).
//!
//! An answer with no rows reads as a record that holds nothing, so such a query
//! is refused before it runs. The scopes and the text of the query alone decide
//! it: an EHR that is not there, and content that is kept back, answer the same.
//! The draft is silent on how a scope bounds a query: our own design (#8752).

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::ehr::scope::refused_query;

use super::execute::{Failure, Planned};
use super::request::AqlQueryRequest;
use super::result_set::build_params;

impl Planned {
    /// The refusal of this query for `request`, when the caller's scopes admit
    /// no row of it.
    pub(super) fn refused(&self, request: &AqlQueryRequest) -> Option<Failure> {
        let reads = &request.composition_reads;
        let unread = match self {
            Self::Single(plan) => reads.unread(&plan.ir),
            // The two halves meet in the subject of the EHR_STATUS.
            Self::Joined(_) => reads.unread_ehr_data(),
            // The log is read under its own access control.
            Self::AccessLog(_) => None,
        };
        unread.map(|unread| Failure::analysis(refused_query(unread)))
    }
}

impl FerroEhrService {
    /// Refuses `aql` when the scopes of `request` admit no row of it, for a
    /// caller that reads something of the store before it runs the query.
    ///
    /// # Errors
    /// [`ServiceError::ScopeRefused`], and for a caller whose scopes do not cover
    /// every template the refusal of a query that does not plan.
    pub(in crate::service) async fn refuse_unread(
        &self,
        aql: &str,
        request: &AqlQueryRequest,
    ) -> Result<(), ServiceError> {
        if request.composition_reads.every() {
            return Ok(());
        }
        let planned = self.plan_query(aql, &build_params(request)).await;
        match planned.map(|planned| planned.refused(request)) {
            Ok(None) => Ok(()),
            Ok(Some(refused)) | Err(refused) => Err(*refused.error),
        }
    }
}
