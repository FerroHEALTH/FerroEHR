// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An act of whoever runs the server, done with a subcommand of the binary.
//!
//! The act calls the service function and leaves the operation record a
//! request leaves: the operator as its principal, the operating-system account
//! as its client, and what the act touched. No openEHR spec governs the
//! operation of a server: our own design.

use std::sync::Arc;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass};
use crate::system_log::recorder::{self, WriteFacts, WriteRecorder};
use crate::versioning::committer::{CommitterIdentity, with_committer};

/// What an operator's act is recorded as.
#[derive(Debug, Clone)]
pub struct Act {
    /// The operation the record names.
    pub operation: &'static str,
    /// What the act does to its object.
    pub action: EventActionCode,
    /// The class of that object.
    pub object: ObjectClass,
    /// The object, where the act's commit does not name it.
    pub object_id: Option<String>,
}

impl Act {
    /// The record of this act by `operator`, which ended with `outcome` and
    /// wrote `written`.
    fn record(
        &self,
        operator: &CommitterIdentity,
        outcome: EventOutcome,
        written: &WriteFacts,
        legal_basis: Option<ehds_logging::regulatory::LegalBasis>,
    ) -> AuditEvent {
        let mut event = AuditEvent::new(self.action, self.object, outcome);
        event.event_type = Some(EventType::rest(self.operation));
        event.user_id.clone_from(&operator.subject);
        event.client_id.clone_from(&operator.client);
        event.ehr_id.clone_from(&written.ehr_id);
        event.object_id = written.object_id.clone().or_else(|| self.object_id.clone());
        event.record_origins(written.origins.clone(), None);
        if let Some(domain) = written.domain {
            event.domain = domain;
        }
        event.legal_basis = legal_basis;
        event
    }
}

impl FerroEhrService {
    /// Runs `work` as `operator` and records it as `act`: in the commit of
    /// what it writes, or with its outcome once it ends, a refusal included.
    ///
    /// # Errors
    /// The failure of `work`, and [`ServiceError::Unrecorded`] when the audit
    /// trail does not take the record of work that ended well.
    pub async fn operate<T>(
        &self,
        operator: CommitterIdentity,
        act: Act,
        work: impl Future<Output = Result<T, ServiceError>>,
    ) -> Result<T, ServiceError> {
        let basis = self.audit_legal_basis();
        let recorder = WriteRecorder::default();
        let (doing, by) = (act.clone(), operator.clone());
        recorder.prime(Arc::new(move |written: &WriteFacts| {
            vec![doing.record(&by, EventOutcome::Success, written, basis)]
        }));
        let done = with_committer(
            Some(operator.clone()),
            recorder::with_recorder(recorder.clone(), Box::pin(self.copying_fences(work))),
        )
        .await
        .map_err(ServiceError::classified);
        self.confirm_reserved(&recorder.reserved());
        if recorder.holds_operation_record() {
            return done;
        }
        let outcome = done
            .as_ref()
            .map_or_else(outcome_of, |_| EventOutcome::Success);
        let record = act.record(&operator, outcome, &WriteFacts::default(), basis);
        let written = self.record_events(vec![record]).await;
        let done = done?;
        written.map(|()| done)
    }

    /// Runs `work`, which commits many times, so that [`Self::operate`]
    /// records it once, with the outcome of the whole.
    ///
    /// # Errors
    /// The failure of `work`.
    pub async fn as_one_act<T>(
        &self,
        work: impl Future<Output = Result<T, ServiceError>>,
    ) -> Result<T, ServiceError> {
        let commits = WriteRecorder::default();
        let done = recorder::with_recorder(commits.clone(), Box::pin(work)).await;
        self.confirm_reserved(&commits.reserved());
        done
    }
}

/// How a failed act is recorded: a refusal of what was asked as a minor
/// failure, a fault of the server as a serious one (DICOM PS3.15 §A.5.1,
/// `EventOutcomeIndicator`).
fn outcome_of(error: &ServiceError) -> EventOutcome {
    match error {
        ServiceError::NotFound(_)
        | ServiceError::BadRequest(_)
        | ServiceError::Conflict(_)
        | ServiceError::VersionConflict(_)
        | ServiceError::Unprocessable { .. }
        | ServiceError::ValidationFailed(_)
        | ServiceError::Restricted(_)
        | ServiceError::Forbidden(_)
        | ServiceError::ScopeRefused(_) => EventOutcome::MinorFailure,
        _ => EventOutcome::SeriousFailure,
    }
}
