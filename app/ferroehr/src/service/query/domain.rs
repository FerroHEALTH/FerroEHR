// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access gates a query of each domain takes from the access evaluator.
//!
//! The access-control decision procedure decides "every access to an EHR"
//! (the FerroEHR access control draft, its decision procedure §Overview), so
//! a clinical query carries the evaluator's condition and the `EHR_ACCESS`
//! readers, and a demographic query, whose parties belong to no EHR, carries
//! neither and reads each party under the Demographic API's rules
//! (`crate::aql::sql`'s gates, #6087). Our own design.

use std::borrow::Cow;

use crate::access_eval::condition::{AccessCondition, current};
use crate::aql::exec::QueryResult;
use crate::aql::ir::{QueryDomain, QueryIr};
use crate::aql::sql::EhrScopeKind;
use crate::aql::sql::one_ehr::names_its_ehrs;
use crate::aql::sql::readers::EhrAccessReaders;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::query::request::{AqlQueryRequest, QueryAccess};

use super::execute::Failure;

/// `precondition` (`400`) for a clinical query stated as an emergency by a
/// caller who may override an opt-out, when its result could not say which
/// EHRs it served and no EHR is `pinned`.
///
/// The override is recorded for each EHR it reached (EHDS Art. 10(2),
/// `docs/law/eu/ehds/text.html`), and here no record could name one. The
/// request and the shape of the query decide, so the refusal is the same
/// whether or not a person opted out. No openEHR spec governs this: our own
/// design (#8920).
fn refuse_unnamed_override(ir: &QueryIr, pinned: Option<&[EhrId]>) -> Result<(), ServiceError> {
    if ir.domain == QueryDomain::Clinical
        && pinned.is_none()
        && !names_its_ehrs(ir)
        && current().is_some_and(|access| access.states_an_emergency_over_opt_outs())
    {
        return Err(ServiceError::precondition(
            "the result of this SELECT DISTINCT does not say which EHRs it was served from, \
             which an emergency access must; name the EHR with `ehr_id` or the \
             `openehr-ehr-id` header, or select `e/ehr_id/value` without DISTINCT"
                .to_owned(),
        ));
    }
    Ok(())
}

impl FerroEhrService {
    /// The EHRs `result` served, each with its served-row count, and each EHR
    /// its rows did not name that the named scope of `request` names
    /// ([`Self::add_named_ehrs`]), or that the text of the query names when
    /// the request reached it over the opt-out of its person: that nothing
    /// was found there is told too.
    pub(super) async fn ehrs_served(
        &self,
        result: &QueryResult,
        request: &AqlQueryRequest,
        pinned: Option<&[EhrId]>,
    ) -> Result<Vec<(String, u64)>, Failure> {
        let mut served_ehrs = result
            .served_ehrs
            .iter()
            .map(|(ehr, count)| (ehr.to_string(), *count))
            .collect();
        if request.ehr_scope_kind != EhrScopeKind::Named {
            return Ok(served_ehrs);
        }
        let mut named = request.ehr_ids.as_slice();
        if let (Some(access), [], Some(in_text @ [ehr_id])) = (current(), named, pinned)
            && access.may_override_opt_out()
        {
            self.ehr_verdict(&access, *ehr_id)
                .await
                .map_err(Failure::analysis)?;
            if access.reached_over_an_opt_out(*ehr_id) {
                named = in_text;
            }
        }
        Box::pin(self.add_named_ehrs(named, &mut served_ehrs))
            .await
            .map_err(Failure::analysis)?;
        Ok(served_ehrs)
    }

    /// The access evaluator's condition the query `ir` applies: the
    /// request's, resolved for the EHRs `pinned` names, on a clinical query;
    /// none on a demographic one, which never judges the request's (#6110).
    ///
    /// # Errors
    /// As [`refuse_unnamed_override`], [`Self::unresolved_condition`] and
    /// [`Self::query_access_condition`].
    pub(super) async fn domain_condition(
        &self,
        ir: &QueryIr,
        request: &AqlQueryRequest,
        pinned: Option<&[EhrId]>,
    ) -> Result<AccessCondition, ServiceError> {
        refuse_unnamed_override(ir, pinned)?;
        match ir.domain {
            QueryDomain::Clinical => {
                let unresolved = Box::pin(self.unresolved_condition(&request.ehr_access)).await?;
                Box::pin(self.query_access_condition(&unresolved, pinned)).await
            }
            QueryDomain::Demographic => Ok(AccessCondition::default()),
        }
    }

    /// The condition `access` names before its care is resolved: the running
    /// request's, judged now, or the given one.
    ///
    /// # Errors
    /// As [`Self::request_access_condition`].
    pub(super) async fn unresolved_condition<'a>(
        &self,
        access: &'a QueryAccess,
    ) -> Result<Cow<'a, AccessCondition>, ServiceError> {
        match access {
            QueryAccess::OfRequest => {
                Ok(Cow::Owned(Box::pin(self.request_access_condition()).await?))
            }
            QueryAccess::Given(given) => Ok(Cow::Borrowed(given)),
        }
    }

    /// The EHRs whose `EHR_ACCESS` objects a query of `domain` reads rows
    /// of: those `condition` leaves the caller on a clinical query, and
    /// every EHR's on a demographic one, which reads no `EHR_ACCESS`.
    ///
    /// # Errors
    /// As [`Self::query_access_readers`].
    pub(super) async fn domain_readers(
        &self,
        domain: QueryDomain,
        condition: &AccessCondition,
    ) -> Result<EhrAccessReaders, ServiceError> {
        match domain {
            QueryDomain::Clinical => Box::pin(self.query_access_readers(condition)).await,
            QueryDomain::Demographic => Ok(EhrAccessReaders::Every),
        }
    }
}
