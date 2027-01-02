// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access record of an override of the EHDS Art. 10 opt-out.

use std::collections::HashMap;

use crate::access_eval::condition::{RequestAccess, current};
use crate::aql::exec::QueryResult;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;

/// The name the access record gives an override of the opt-out.
pub(in crate::service) const OPT_OUT_OVERRIDE: &str = "access-opt-out-override";

impl FerroEhrService {
    /// Record that the running request reached each EHR among `ehr_ids` under
    /// the EHDS Art. 10(2) override of its opt-out, once per EHR in a request,
    /// all in one write; an EHR whose verdict lifted no opt-out, or that the
    /// request did not judge, records nothing.
    ///
    /// Each record carries the declared purpose and the emergency
    /// justification with its reason, beside the access record of the
    /// request itself.
    ///
    /// # Errors
    /// As [`Self::record_events`]: an answer whose records cannot be written is
    /// not given.
    pub async fn record_access_opt_out_overrides(
        &self,
        ehr_ids: &[EhrId],
    ) -> Result<(), ServiceError> {
        let Some(access) = current() else {
            return Ok(());
        };
        if !self.audit_enabled() {
            return Ok(());
        }
        let records: Vec<_> = access
            .newly_overridden(ehr_ids)
            .into_iter()
            .map(|ehr_id| {
                self.mark_record(
                    crate::system_log::event::EventActionCode::Execute,
                    ehr_id,
                    None,
                    OPT_OUT_OVERRIDE,
                )
            })
            .collect();
        if records.is_empty() {
            return Ok(());
        }
        self.record_accesses(records).await
    }

    /// [`Self::record_access_opt_out_overrides`] of the EHRs `served` an
    /// answer names with their row counts, as its access records name them.
    ///
    /// # Errors
    /// As [`Self::record_access_opt_out_overrides`], and the fault of an id
    /// that names no EHR.
    pub async fn record_served_overrides(
        &self,
        served: &[(String, u64)],
    ) -> Result<(), ServiceError> {
        if !current().is_some_and(|access| access.may_override_opt_out()) {
            return Ok(());
        }
        let served: Vec<EhrId> = served
            .iter()
            .map(|(ehr_id, _)| ehr_id.parse())
            .collect::<Result<_, _>>()
            .map_err(|error| ServiceError::internal("read the id of a served EHR", error))?;
        self.record_access_opt_out_overrides(&served).await
    }

    /// Judges again each EHR `result` served whose verdict rests on other
    /// access settings than its rows do, and answers whether one still does:
    /// its settings changed since the rows were read. No statement while this
    /// process holds the settings in force.
    ///
    /// # Errors
    /// As [`Self::ehr_access_entries`].
    pub(in crate::service) async fn judged_on_other_settings(
        &self,
        access: &RequestAccess,
        result: &QueryResult,
    ) -> Result<bool, ServiceError> {
        let carried: HashMap<uuid::Uuid, Option<i32>> =
            result.settled_ehrs.iter().copied().collect();
        // Whether the verdict rests on other settings than the rows, where they say which.
        let differs = |ehr_id: &EhrId| {
            let judged_on = access
                .judgement(*ehr_id)
                .and_then(|judged| judged.entry.revision.settings);
            match carried.get(&ehr_id.0) {
                Some(None) => false,
                Some(version) => judged_on != *version,
                None => judged_on.is_some(),
            }
        };
        let other: Vec<EhrId> = result
            .served_ehrs
            .iter()
            .map(|(ehr, _)| EhrId(*ehr))
            .filter(|ehr_id| carried.get(&ehr_id.0) == Some(&None) || differs(ehr_id))
            .collect();
        self.judge_in_store(access, &other).await?;
        Ok(other.iter().any(differs))
    }

    /// Judges each of `ehrs` by the access settings the store holds, read in
    /// one statement, whatever this process held of them; no statement for
    /// none.
    ///
    /// # Errors
    /// As [`Self::ehr_access_entries`].
    pub(super) async fn judge_in_store(
        &self,
        access: &RequestAccess,
        ehrs: &[EhrId],
    ) -> Result<(), ServiceError> {
        for ehr_id in ehrs {
            self.ehr_access.forget(*ehr_id).await;
        }
        for (ehr_id, entry) in self.ehr_access_entries(ehrs).await? {
            access.judge_ehr(ehr_id, &entry).await?;
        }
        Ok(())
    }
}
