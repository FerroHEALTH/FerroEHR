// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR that was physically deleted here (GDPR Art. 17) does not come back with an
//! EHR Extract: an import under its id is refused, also into an EHR that was created
//! under that id since, and so is an extract that was made of it, under any id. Nor does
//! a document whose content was erased with the EHR it was moved to (#8829), or a party
//! ([`crate::versioning::import_parties`]).
//!
//! The answer is the one for an id that is in use, because who was erased is for the
//! controller alone ([`crate::service::admin::existence`]); the server's log and an
//! access record name the reason. ITS-REST lets a create use the id again
//! (`409_EHR_with_id` names an existing EHR), and no openEHR spec governs an import
//! after a physical deletion: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::{Clash, Refusal};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::message::import_containers::made_of;
use crate::service::message::received::Received;
use crate::storage::erasure;
use crate::system_log::event::{EventActionCode, EventOutcome};
use crate::versioning::import::{ImportContainer, held_elsewhere};

/// The register the access record of a refused import under the id of an erased EHR names.
const ERASED_ID: &str = "erased-ehr-id";

/// The register the access record of a refused import of an erased document names.
const ERASED_DOCUMENT: &str = "erased-document-id";

/// The register the access record of a refused import of an erased party names.
const ERASED_PARTY: &str = "erased-party-id";

/// The `409` of an import under an id another EHR has, or an erased one had.
pub(super) fn id_taken(ehr_id: EhrId) -> ServiceError {
    ServiceError::Conflict(Refusal::new(
        Clash::DuplicateEhrId,
        format!("the EHR id {ehr_id} cannot be used for an import here"),
    ))
}

/// What an extract brings that may have been erased here, and what of it was.
#[derive(Debug, Default)]
pub(super) struct Brought {
    /// The EHR the extract was made of.
    source: Option<EhrId>,
    /// Its objects with a version, in the order an import lands them.
    objects: Vec<VoId>,
    /// Its documents that carry a content.
    documents: Vec<VoId>,
    source_erased: bool,
    erased: Vec<Uuid>,
    /// Its objects that an EHR other than the target holds.
    held: Vec<Uuid>,
    /// Whether the id of the target was an erased EHR's, or is not free for a clone.
    target_taken: bool,
}

impl Brought {
    /// Takes up whose `received` is and the `containers` of it. A version without a content is
    /// of a deleted document and brings nothing back.
    ///
    /// # Errors
    /// Those of [`made_of`].
    pub(super) fn carries(
        &mut self,
        received: &Received,
        containers: &[ImportContainer],
    ) -> Result<(), ServiceError> {
        self.source = made_of(received)?;
        self.objects = containers
            .iter()
            .filter(|container| !container.versions.is_empty())
            .map(|container| container.vo_id)
            .collect();
        self.documents = containers
            .iter()
            .filter(|container| container.versions.iter().any(|one| !one.data.is_null()))
            .map(|container| container.vo_id)
            .collect();
        Ok(())
    }

    /// Reads what of it was erased here, also by a deletion the transaction of `conn` waited
    /// for, and what an EHR other than `target` holds. Where `vacant`, `target` is for a clone
    /// to take, so the store may not hold it either.
    ///
    /// # Errors
    /// A failure of the store.
    pub(super) async fn looked_up(
        &mut self,
        conn: &mut PgConnection,
        target: EhrId,
        vacant: bool,
    ) -> Result<(), ServiceError> {
        let brought = (&*self.objects, &*self.documents);
        let found = erasure::erased_among(conn, target, self.source, brought).await?;
        self.target_taken = found.target_erased || (vacant && found.target_held);
        self.source_erased = found.source_erased;
        self.erased = found.documents;
        self.held = found.held;
        Ok(())
    }

    /// Whether an EHR other than the target holds the object `id`, or held it until it was
    /// erased, as [`Self::looked_up`] read it.
    pub(super) fn is_elsewhere(&self, id: VoId) -> bool {
        self.source_erased || self.erased.contains(&id.0) || self.held.contains(&id.0)
    }

    /// Refuses an import into the EHR `target` when [`Self::looked_up`] found that the EHR of
    /// that id was erased, that the extract was made of an erased EHR, or that it brings the
    /// content of an erased document.
    ///
    /// Each answer is the one for an id that is in use. What another EHR holds is refused here
    /// too, so an extract of an erased EHR and one of an EHR that is here get one answer at
    /// one place: that of the first object another EHR holds or held.
    ///
    /// # Errors
    /// `ehr_create_fail_duplicate_id` (`409`), and `conflict` (`409`) for an object.
    pub(super) fn nothing_erased(&self, target: EhrId) -> Result<(), ServiceError> {
        if self.target_taken {
            return Err(id_taken(target));
        }
        let refused = self
            .objects
            .iter()
            .find(|object| self.is_elsewhere(**object));
        refused.map_or(Ok(()), |object| Err(held_elsewhere(*object)))
    }

    /// Looks up what it brings and refuses the import as [`Self::nothing_erased`] does.
    ///
    /// # Errors
    /// Those of [`Self::looked_up`] and [`Self::nothing_erased`].
    pub(super) async fn never_erased(
        &mut self,
        conn: &mut PgConnection,
        target: EhrId,
        vacant: bool,
    ) -> Result<(), ServiceError> {
        self.looked_up(conn, target, vacant).await?;
        self.nothing_erased(target)
    }
}

impl FerroEhrService {
    /// `refused`, the refusal of an import of what `brought` holds into the EHR `target`.
    /// When something of it was erased here, the server's log and the access log say so.
    ///
    /// The failure to read the register or to write the record is answered in its place.
    pub(super) async fn import_refused(
        &self,
        target: EhrId,
        brought: &Brought,
        refused: ServiceError,
    ) -> ServiceError {
        match self.brought_noted(target, brought).await {
            Ok(()) => self.id_refused(target, refused).await,
            Err(error) => error,
        }
    }

    /// Notes the erased EHR the extract was made of and each erased document it brought.
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`].
    async fn brought_noted(&self, target: EhrId, brought: &Brought) -> Result<(), ServiceError> {
        if let Some(source) = brought.source.filter(|_| brought.source_erased) {
            tracing::warn!(%source, "an import was refused: the extract is of an EHR that was erased here");
            self.erased_import_recorded(source, None, ERASED_ID).await?;
        }
        for document in &brought.erased {
            tracing::warn!(%document, "an import was refused: the content of this document was erased here");
            self.erased_import_recorded(target, Some(VoId(*document)), ERASED_DOCUMENT)
                .await?;
        }
        Ok(())
    }

    /// Writes the access record of an import that was refused for what was erased here.
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`].
    async fn erased_import_recorded(
        &self,
        ehr_id: EhrId,
        document: Option<VoId>,
        register: &str,
    ) -> Result<(), ServiceError> {
        if !self.audit_enabled() {
            return Ok(());
        }
        let mut record = self.mark_record(EventActionCode::Create, ehr_id, document, register);
        record.outcome = EventOutcome::MinorFailure;
        record.result_count = None;
        crate::system_log::stamp_origin(&mut record);
        Box::pin(self.record_access(record)).await
    }

    /// `refused`, the refusal of an import under the id `ehr_id`. When the EHR of that id
    /// was erased, the server's log and the access log say so.
    ///
    /// The failure to read the register or to write the record is answered in its place.
    async fn id_refused(&self, ehr_id: EhrId, refused: ServiceError) -> ServiceError {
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
        self.erased_import_recorded(ehr_id, None, ERASED_ID).await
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
