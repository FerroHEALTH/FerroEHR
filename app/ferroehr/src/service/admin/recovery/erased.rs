// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a replay does for the lines of the journal that say something was erased.
//!
//! Every id an erasure took content from has a line of its own. The replay takes each out
//! of the store, and holds the ones the store lacks in the register that an import, a load
//! and the identity feed ask (#8711, #8721, #8696). GDPR Art. 17 does not end with a
//! restore; no specification governs one: our own design.

use uuid::Uuid;

use super::Standing;
use super::journal::{NOT_IN_FORCE, REPLAY, failed};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{AllocatedVoId, EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::admin::delete::Restrictions;
use crate::service::operator::Act;
use crate::storage::version_repo::meta;
use crate::storage::version_repo::read::VersionAt;
use crate::storage::{ehr_repo, erasure, marks, moved_documents};
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::change::{Change, Write, WriteEnvelope};
use crate::versioning::committer::CommitterIdentity;
use crate::versioning::object_version_id::{object_version_id, parse_object_version_id};
use crate::versioning::restriction::putting_back;
use crate::withdrawals::access::{MovedOn, State};
use crate::withdrawals::restore::Owed;
use crate::withdrawals::store::Store;

/// What a person does about an erased EHR that holds a document which is another person's,
/// or may be.
///
/// NOTE: GDPR Art. 5(1)(f), a replay destroys nobody's data by accident, so a person looks.
pub(super) const HELD: &str = "this record was erased, and a document in it is another person's \
     or may be, so the record is kept under a restriction and nobody is shown it: close this act \
     of a journal, lift the restriction, write what is another person's into their record, and erase this one \
     again";

/// The note on the restriction of an EHR that is [`HELD`].
const HELD_NOTE: &str = "held by the replay after a restore";

/// What to do about an act that stands `standing` on an EHR with documents of `others`.
pub(super) fn held(standing: Standing, others: Option<&Vec<Uuid>>) -> Option<&'static str> {
    (standing == Standing::ByHand && others.is_some()).then_some(HELD)
}

impl FerroEhrService {
    /// Holds the object of `act`, which was erased, in the register of `store` with the time
    /// of its line, whether or not the backup held it.
    pub(super) async fn register_erased(
        &self,
        operator: &CommitterIdentity,
        store: &Store,
        act: &Owed,
    ) -> Result<(), ServiceError> {
        let recorded = Act {
            operation: REPLAY,
            action: EventActionCode::Update,
            object: ObjectClass::ApplicationActivity,
            object_id: Some(format!("erased:{}", act.id)),
        };
        let registered = async {
            let written = store.register_erased(act.sealed.object, act.at);
            written.await.map_err(failed(store))
        };
        self.operate(operator.clone(), recorded, registered).await
    }

    /// How the store stands to the erasure of the content of `document`.
    pub(super) async fn document_standing(&self, document: VoId) -> Result<Standing, ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        let emptied = moved_documents::document_emptied(&mut conn, document).await?;
        Ok(match emptied {
            None => Standing::NotInStore,
            Some(true) => Standing::AlreadyDone,
            Some(false) => Standing::ToDo,
        })
    }

    /// Erases the content of `document` and reads the store again to know that it is gone.
    pub(super) async fn erase_document_again(&self, document: VoId) -> Result<(), ServiceError> {
        self.erase_moved_document(document).await?;
        match self.document_standing(document).await? {
            Standing::ToDo => Err(ServiceError::exception(NOT_IN_FORCE)),
            _ => Ok(()),
        }
    }

    /// Erases `ehr` again, whatever restriction the backup has on it or on a document that
    /// was moved into it: that was weighed when the EHR was erased.
    ///
    /// A document in it that is another person's goes to their record first, as `moved_on`
    /// of its line says. Where one cannot, or no line says it and one may be there, nothing
    /// is erased: the whole EHR is put under a restriction and left to a person
    /// ([`Standing::ByHand`]).
    pub(super) async fn erase_ehr_again(
        &self,
        ehr: EhrId,
        moved_on: Option<&[MovedOn]>,
    ) -> Result<Standing, ServiceError> {
        let goes = match moved_on {
            Some(moved_on) => self.move_on_again(ehr, moved_on).await,
            None => self.of_others(ehr).await.map(|others| others.is_none()),
        };
        if !matches!(goes, Ok(true)) {
            self.hold(ehr).await?;
            return goes.map(|_| Standing::ByHand);
        }
        // An EHR the store no longer has was erased beside the replay.
        let _erased_here = self.erase_ehr(ehr, Restrictions::Weighed).await?;
        Ok(Standing::Done)
    }

    /// The documents of `act`, whose EHR is to be erased or is held, that are another
    /// person's or may be; `None` where none is.
    pub(super) async fn documents_of_others(
        &self,
        store: &Store,
        act: &Owed,
        standing: Standing,
    ) -> Result<Option<Vec<Uuid>>, ServiceError> {
        let still_here = matches!(standing, Standing::ToDo | Standing::ByHand);
        if !still_here || !store.clinical() || !act.sealed.state.is_erased() {
            return Ok(None);
        }
        let ehr = EhrId(act.sealed.object);
        if act.sealed.state == State::Erased {
            return self.of_others(ehr).await;
        }
        let mut here = Vec::new();
        for moved in act.sealed.state.moved_on() {
            let owner = meta::vo_owner_kind(&self.pool, VoId(moved.document)).await?;
            if owner.is_some_and(|(owner, ..)| owner == Some(ehr)) {
                here.push(moved.document);
            }
        }
        Ok((!here.is_empty()).then_some(here))
    }

    /// The documents in `ehr` that may be another person's by now, where nothing says what
    /// moved on from it: also where its patient is one of a merge that stands in the backup.
    async fn of_others(&self, ehr: EhrId) -> Result<Option<Vec<Uuid>>, ServiceError> {
        let documents = {
            let mut conn = acquire(&self.pool).await?;
            moved_documents::may_have_moved_on(&mut conn, ehr).await?
        };
        if documents.is_some() {
            return Ok(documents);
        }
        let subject = ehr_repo::ehr_subject_columns(&self.pool, ehr).await?;
        let Some((Some(id), Some(namespace))) = subject else {
            return Ok(None);
        };
        let mut conn = acquire(&self.demographic_pool).await?;
        let merged = moved_documents::stands_merged(&mut conn, (&namespace, &id)).await?;
        Ok(merged.then(Vec::new))
    }

    /// Puts each of `moved_on` the backup has in `ehr` into the record it went to, under the
    /// id it had there; whether all of them are there now.
    async fn move_on_again(&self, ehr: EhrId, moved_on: &[MovedOn]) -> Result<bool, ServiceError> {
        let mut all = true;
        for moved in moved_on {
            all &= self.put_in_its_record(ehr, moved).await?;
        }
        Ok(all)
    }

    async fn put_in_its_record(&self, ehr: EhrId, moved: &MovedOn) -> Result<bool, ServiceError> {
        let at = VersionAt::Current(VoId(moved.document));
        // The backup may have it under a restriction, which the erasure was weighed against.
        let read = crate::versioning::read::read(&self.pool, self.spec_profile, at);
        let read = putting_back(read).await?;
        let Some(read) = read.filter(|read| read.ehr_id == Some(ehr)) else {
            return Ok(true);
        };
        let from = object_version_id(read.vo_id, &read.creating_system_id, read.tree);
        let (became, _, _) = parse_object_version_id(&moved.became)
            .map_err(|error| ServiceError::internal("read where a document went", error))?;
        let (to, became) = (EhrId(moved.to), VoId(became));
        // Also where it cannot go: once a person erased `ehr`, its next line says it again.
        moved_documents::went_on(&mut *acquire(&self.pool).await?, ehr, moved, &from).await?;
        if meta::vo_owner_kind(&self.pool, became).await?.is_none() {
            let there = erasure::ehr_created(&mut *acquire(&self.pool).await?, to).await?;
            let mut held = read.canonical;
            let (Some(_), Some(document)) = (there, held.as_object_mut()) else {
                return Ok(false);
            };
            document.remove("uid");
            let envelope = WriteEnvelope {
                lifecycle_state: Some(read.lifecycle_state),
                lifecycle_text: read.lifecycle_state_text,
                ..WriteEnvelope::default()
            };
            let lost = AllocatedVoId::lost(became);
            let again = Change::create_again(lost, Body::Canonical(held), envelope);
            let audit = self.audit(
                change_type::CREATION,
                "Moved again after a restore, into the record it was in",
            );
            let written = self.commit_one(&self.pool, async move |_tx| {
                Ok(Write::new(Some(to), again, audit))
            });
            Box::pin(putting_back(written))
                .await
                .map_err(ServiceError::flattened)?;
        }
        Ok(true)
    }

    /// Restricts the processing of `ehr` as a whole, unless it is.
    async fn hold(&self, ehr: EhrId) -> Result<(), ServiceError> {
        let held = marks::restrictions(&self.pool, ehr).await?;
        if held
            .iter()
            .any(|one| one.vo_id.is_none() && one.lifted_at.is_none())
        {
            return Ok(());
        }
        // NOTE: GDPR Art. 18(1)(a), until the controller has verified whose data they are.
        self.restrict_processing(ehr, None, "gdpr-18-1-a", Some(HELD_NOTE))
            .await?;
        Ok(())
    }
}
