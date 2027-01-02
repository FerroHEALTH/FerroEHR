// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR that was physically deleted here (GDPR Art. 17) does not come back with an
//! EHR Extract: an import under its id is refused, also into an EHR that was created
//! under that id since. Nor does a party ([`crate::versioning::import_parties`]).
//!
//! The answer is the one for an id that is in use, because who was erased is for the
//! controller alone ([`crate::service::admin::existence`]); the server's log and an
//! access record name the reason. ITS-REST lets a create use the id again
//! (`409_EHR_with_id` names an existing EHR), and no openEHR spec governs an import
//! after a physical deletion: our own design.

use sqlx::PgConnection;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::{Clash, Refusal};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::erasure;
use crate::system_log::event::{EventActionCode, EventOutcome};

/// The register the access record of a refused import under the id of an erased EHR names.
const ERASED_ID: &str = "erased-ehr-id";

/// The register the access record of a refused import of an erased party names.
const ERASED_PARTY: &str = "erased-party-id";

/// The `409` of an import under an id another EHR has, or an erased one had.
pub(super) fn id_taken(ehr_id: EhrId) -> ServiceError {
    ServiceError::Conflict(Refusal::new(
        Clash::DuplicateEhrId,
        format!("the EHR id {ehr_id} cannot be used for an import here"),
    ))
}

/// Refuses a clone into the id of an EHR this store holds or erased.
///
/// # Errors
/// `ehr_create_fail_duplicate_id` (`409`), and a failure of the store.
pub(super) async fn free_target(
    conn: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<(), ServiceError> {
    match erasure::existence(conn, &[ehr_id]).await?.first() {
        Some((_, false, None, _)) | None => Ok(()),
        Some(_) => Err(id_taken(ehr_id)),
    }
}

/// Refuses the clone whose transaction just inserted the row of `ehr_id`, when the EHR
/// of that id was erased, also by a deletion the insert waited for.
///
/// # Errors
/// `ehr_create_fail_duplicate_id` (`409`), and a failure of the store.
pub(super) async fn never_erased(tx: &mut PgConnection, ehr_id: EhrId) -> Result<(), ServiceError> {
    match erasure::existence(tx, &[ehr_id]).await?.first() {
        Some((_, _, Some(_), _)) => Err(id_taken(ehr_id)),
        _ => Ok(()),
    }
}

/// Refuses an import into the EHR `ehr_id` that was created after the EHR of that id was
/// erased, so the erased content does not come back in it.
///
/// # Errors
/// `ehr_create_fail_duplicate_id` (`409`), and a failure of the store.
pub(super) async fn not_erased_before(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<(), ServiceError> {
    if erasure::erased_id(tx, ehr_id).await? {
        return Err(id_taken(ehr_id));
    }
    Ok(())
}

impl FerroEhrService {
    /// `refused`, the refusal of an import under the id `ehr_id`. When the EHR of that id
    /// was erased, the server's log and the access log say so.
    ///
    /// The failure to read the register or to write the record is answered in its place.
    pub(super) async fn id_refused(&self, ehr_id: EhrId, refused: ServiceError) -> ServiceError {
        match &refused {
            ServiceError::Conflict(clash) if clash.kind == Clash::DuplicateEhrId => {}
            _ => return refused,
        }
        match self.erased_id_noted(ehr_id).await {
            Ok(()) => refused,
            Err(error) => error,
        }
    }

    /// Notes that an import was refused for the id of the erased EHR `ehr_id`, if it is one.
    ///
    /// # Errors
    /// A failure of the store, and [`ServiceError::Unrecorded`].
    async fn erased_id_noted(&self, ehr_id: EhrId) -> Result<(), ServiceError> {
        if !erasure::erased_id(&mut *acquire(&self.pool).await?, ehr_id).await? {
            return Ok(());
        }
        tracing::warn!(%ehr_id, "an import was refused: the EHR of this id was erased here");
        if !self.audit_enabled() {
            return Ok(());
        }
        let mut record = self.mark_record(EventActionCode::Create, ehr_id, None, ERASED_ID);
        record.outcome = EventOutcome::MinorFailure;
        record.result_count = None;
        crate::system_log::stamp_origin(&mut record);
        Box::pin(self.record_access(record)).await
    }

    /// `refused`, the refusal of an import that brings `parties`. When one of them was
    /// erased and is not here, the server's log and the access log say so.
    ///
    /// The failure to read the register or to write the record is answered in its place.
    pub(super) async fn party_refused(
        &self,
        parties: &[VoId],
        refused: ServiceError,
    ) -> ServiceError {
        if !matches!(refused, ServiceError::Conflict(_)) {
            return refused;
        }
        crate::party_binding::joined::note_refused(&self.demographic_pool, &refused).await;
        match self.erased_parties_noted(parties).await {
            Ok(()) => refused,
            Err(error) => error,
        }
    }

    /// Notes for each of `parties` that was erased and is not here that its import was
    /// refused.
    ///
    /// # Errors
    /// A failure of the store, and [`ServiceError::Unrecorded`].
    async fn erased_parties_noted(&self, parties: &[VoId]) -> Result<(), ServiceError> {
        let erased = {
            let mut conn = acquire(&self.demographic_pool).await?;
            erasure::erased_parties(&mut conn, parties).await?
        };
        for party in erased.into_keys() {
            tracing::warn!(%party, "an import was refused: this party was erased here");
            if self.audit_enabled() {
                let object = format!("{ERASED_PARTY}:{party}");
                let mut record = self.party_record(EventActionCode::Create, object, None);
                record.outcome = EventOutcome::MinorFailure;
                crate::system_log::stamp_origin(&mut record);
                Box::pin(self.record_access(record)).await?;
            }
        }
        Ok(())
    }
}
