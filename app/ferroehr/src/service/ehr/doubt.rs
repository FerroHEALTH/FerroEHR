// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a request is told of a record of which nobody knows yet which of two patients it
//! is of, and the refusal of a new document in one that opens for nobody (#8840).
//!
//! No openEHR spec governs it: our own design.

use std::sync::Arc;

use super::access_judge::unwritten;
use crate::access_eval::condition::current;
use crate::access_eval::procedure::{Grounds, Outcome};
use crate::access_eval::scope::Item;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::ehr_repo::{self, RecordNotices};
use crate::storage::record_doubt;
use crate::storage::version_repo::gate::Gate;
use crate::versioning::change::precondition::closed_error;
use crate::versioning::contribution::PlannedVersion;

/// `notices` of `ehr_id` as the running request that reads it is told them.
///
/// Of a doubt learns who may read the EHR, and not by a justification, an emergency among
/// them (#8840): a look-up by the subject also names an EHR to who may not read it. No
/// openEHR spec governs it: our own design.
pub(super) fn told(ehr_id: EhrId, notices: RecordNotices) -> RecordNotices {
    RecordNotices {
        in_doubt_since: doubt_told(ehr_id, notices.in_doubt_since).filter(|_| {
            current().is_none_or(|access| {
                access
                    .verdict(ehr_id)
                    .is_some_and(|verdict| verdict.outcome(&Item::Ehr) == Outcome::Admit)
            })
        }),
        ..notices
    }
}

/// Whether a caller admitted on `grounds` is told of a doubt: not by a justification, an
/// emergency among them. Every answer that tells one asks here.
const fn is_told(grounds: &Grounds) -> bool {
    grounds.justification.is_none()
}

/// `since` as the running request that writes into `ehr_id` is told of the doubt.
pub(in crate::service) fn doubt_told(
    ehr_id: EhrId,
    since: Option<jiff::Timestamp>,
) -> Option<jiff::Timestamp> {
    let since = since?;
    let told = current()
        .and_then(|access| access.verdict(ehr_id))
        .is_none_or(|verdict| is_told(&verdict.grounds));
    told.then_some(since)
}

/// Refuses the new documents of `plan` in the EHR `gate` read when it opens for nobody,
/// and answers since when the running request is told of the doubt.
///
/// # Errors
/// `409` for a new document in a record that is in doubt or of nobody.
pub(in crate::service) fn admits(
    ehr_id: Option<EhrId>,
    gate: Option<&Gate>,
    plan: &[PlannedVersion],
) -> Result<Option<jiff::Timestamp>, ServiceError> {
    let Some((ehr_id, gate)) = ehr_id.zip(gate) else {
        return Ok(None);
    };
    let mut members = plan.iter();
    let new = members.any(|member| member.target.is_none() && member.data.is_some());
    match gate.closed.filter(|_| new) {
        Some(closed) => Err(closed_error(ehr_id, closed)),
        None => Ok(doubt_told(ehr_id, gate.in_doubt_since)),
    }
}

impl FerroEhrService {
    /// Since when a record that can be the subject's is in doubt, for a request that asks
    /// for the EHR of `subject`, which has none (#8840). `None` for a caller who could not
    /// read that EHR, or only by a justification.
    ///
    /// # Errors
    /// `service_overloaded` (`503`) when a store cannot be read.
    pub async fn doubt_without_a_record(
        &self,
        subject: &EhrSubject,
    ) -> Result<Option<jiff::Timestamp>, ServiceError> {
        let (namespace, id) = (subject.namespace.as_str(), subject.id.as_str());
        let since = record_doubt::since(&self.pool, namespace, id).await?;
        let Some(since) = since else {
            return Ok(None);
        };
        let held = ehr_repo::ehr_id_by_subject(&self.pool, id, namespace).await?;
        if held.is_some() {
            return Ok(None);
        }
        let Some(access) = current() else {
            return Ok(Some(since));
        };
        let verdict = access
            .judge_ehr(
                EhrId(uuid::Uuid::now_v7()),
                &Arc::new(unwritten(Some(subject))),
            )
            .await?;
        let reads = verdict.outcome(&Item::Ehr) == Outcome::Admit && is_told(&verdict.grounds);
        Ok(reads.then_some(since))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use openehr_rm::draft::access_control::terminology::{
        AccessDefault, CallerKind, OperationClass,
    };

    use super::told;
    use crate::access_eval::condition::{Asking, InForce, RequestAccess, with_request_access};
    use crate::access_eval::procedure::Caller;
    use crate::access_eval::scope::CategoryIndex;
    use crate::ids::EhrId;
    use crate::party_binding::grants::caller::facts::CallerFacts;
    use crate::service::ehr::access_rule::SettingsCaller;
    use crate::storage::ehr_repo::RecordNotices;

    /// A professional's request that has judged no EHR.
    fn judged_nothing() -> Arc<RequestAccess> {
        Arc::new(RequestAccess::new(
            Caller {
                kind: CallerKind::Professional,
                party: None,
                own_ehrs: Vec::new(),
                patient_grants_only: false,
                acts_for: Vec::new(),
                facts: CallerFacts::default(),
                administrator: false,
                settings: SettingsCaller::new(false, false, None),
                lacks_consent_reference: false,
            },
            Asking {
                operation: OperationClass::Read,
                purpose: None,
                reason: None,
                opt_out_override: false,
                episodes: None,
            },
            InForce {
                policy: None,
                categories: CategoryIndex::default(),
                server_default: AccessDefault::Open,
                now: jiff::Timestamp::UNIX_EPOCH,
                grants: None,
            },
        ))
    }

    #[tokio::test]
    async fn a_request_that_did_not_judge_the_record_is_not_told() {
        let ehr_id = EhrId(uuid::Uuid::nil());
        let notices = RecordNotices {
            in_doubt_since: Some(jiff::Timestamp::UNIX_EPOCH),
            ..RecordNotices::default()
        };
        let operator = told(ehr_id, notices);
        assert_eq!(operator.in_doubt_since, notices.in_doubt_since);
        let asked = with_request_access(judged_nothing(), async { told(ehr_id, notices) }).await;
        assert_eq!(asked.in_doubt_since, None);
    }
}
