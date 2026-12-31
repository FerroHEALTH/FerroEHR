// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a replay does for the lines of the journal that say something was erased.
//!
//! Every id an erasure took content from has a line of its own. The replay takes each out
//! of the store, and holds the ones the store lacks in the register that an import, a load
//! and the identity feed ask (#8711, #8721, #8696). GDPR Art. 17 does not end with a
//! restore; no specification governs one: our own design.

use super::Standing;
use super::journal::{NOT_IN_FORCE, REPLAY, failed};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::operator::Act;
use crate::storage::erasure;
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::committer::CommitterIdentity;
use crate::withdrawals::restore::Owed;
use crate::withdrawals::store::Store;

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
        let emptied = erasure::document_emptied(&mut conn, document).await?;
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

    /// Erases `ehr` again. What was moved into it is erased where it stands first, whatever
    /// restriction the backup has on it: that was weighed when the EHR was erased.
    pub(super) async fn erase_ehr_again(&self, ehr: EhrId) -> Result<(), ServiceError> {
        let moved = {
            let mut conn = acquire(&self.pool).await?;
            erasure::moved_into(&mut conn, &[ehr]).await?
        };
        for document in moved {
            self.erase_moved_document(document.vo_id).await?;
        }
        self.admin_ehr_delete(ehr).await
    }
}
