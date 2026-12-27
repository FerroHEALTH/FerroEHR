// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR Extract import checks of the `EHR_STATUS` and the `EHR_ACCESS`:
//! an EHR holds exactly one of each (RM ehr `ehr.adoc`, `EHR.ehr_status` and
//! `EHR.ehr_access` 1..1).

use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::versioning::import::ImportContainer;
use crate::versioning::{Kind, lifecycle};

/// Refuses a singleton container (`EHR_STATUS`, `EHR_ACCESS`) whose object
/// id differs from the one the EHR already holds, read on `tx`.
///
/// `EHR.ehr_status` and `EHR.ehr_access` are 1..1 (RM ehr, EHR class), so a
/// matching id is an append (master06 §Copying Case 3, handled in
/// `commit_import`) and a different one is a second object. FOLDERs are not
/// singletons: each first-received hierarchy joins `EHR.folders` (RM ehr
/// master04 §Folders).
///
/// `tx` holds the EHR row lock. Outside EHR creation only an import adds a
/// singleton object, and every import holds that lock to commit, so this
/// read sees each one that finished first.
///
/// # Errors
/// [`ServiceError::Conflict`] on a second singleton; a storage error if
/// the current object cannot be read.
pub(super) async fn reject_second_singleton(
    tx: &mut sqlx::PgConnection,
    ehr_id: EhrId,
    containers: &[ImportContainer],
) -> Result<(), ServiceError> {
    for container in containers {
        if matches!(container.kind, Kind::EhrStatus | Kind::EhrAccess)
            && let Some(existing) =
                crate::storage::version_repo::meta::current_vo(tx, ehr_id, container.kind.as_str())
                    .await?
            && existing.vo_id != container.vo_id
        {
            return Err(ServiceError::conflict(format!(
                "EHR {ehr_id} already has a {} ({}); cannot import a second one ({})",
                container.kind.as_str(),
                existing.vo_id,
                container.vo_id
            )));
        }
    }
    Ok(())
}

/// An EHR holds at most one of each singleton versioned object (`EHR_STATUS`,
/// `EHR_ACCESS` — RM ehr, EHR class `ehr_status`/`ehr_access` 1..1); an extract
/// carrying two distinct containers of one such kind cannot be imported. FOLDER
/// hierarchies are unbounded (`EHR.folders`, RM ehr master04 §Folders), so an
/// extract may carry several.
pub(super) fn reject_duplicate_singleton_containers(
    containers: &[ImportContainer],
) -> Result<(), ServiceError> {
    for singleton in [Kind::EhrStatus, Kind::EhrAccess] {
        if containers.iter().filter(|c| c.kind == singleton).count() > 1 {
            return Err(ServiceError::precondition(format!(
                "extract carries more than one {} versioned object; an EHR holds at most one",
                singleton.as_str()
            )));
        }
    }
    Ok(())
}

/// Refuses an extract that would put a deleted `EHR_STATUS` or `EHR_ACCESS` in
/// force: both are 1..1 (RM ehr, EHR class), so neither is ever deleted.
pub(super) fn reject_deleted_singletons(
    containers: &[ImportContainer],
) -> Result<(), ServiceError> {
    for container in containers {
        if let Some(attribute) = container.kind.mandatory_attribute()
            && container
                .head()
                .is_some_and(|head| head.lifecycle_state == lifecycle::state::DELETED)
        {
            return Err(ServiceError::precondition(format!(
                "the extract's latest {} version is deleted; EHR.{attribute} is mandatory \
                 (RM ehr, EHR class, {attribute}: 1..1)",
                container.kind.as_str()
            )));
        }
    }
    Ok(())
}
