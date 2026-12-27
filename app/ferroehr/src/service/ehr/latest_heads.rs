// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Brings the head row of each `COMPOSITION`, `EHR_STATUS` and `FOLDER` to the
//! version of it that was added last.
//!
//! The head names the latest version, on the trunk or a branch (RM common
//! `VERSIONED_OBJECT.latest_version`; [`crate::versioning::latest`]). A
//! replica of a release that names the latest of the trunk can leave another head,
//! and only an object with a branch can have one. So every start looks at those,
//! by the index on the version tree, and moves the head of each that has a later
//! version. No openEHR spec governs an upgrade: our own design.

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::demographic::latest_heads::store_failed;
use crate::storage::error::StorageError;
use crate::storage::version_repo::import::{Behind, behind_latest, named_by_heads, sync_heads};

/// The objects one transaction moves, so a commit to one of them waits for a
/// moment only.
const BATCH: usize = 200;

impl FerroEhrService {
    /// Moves the head of every `COMPOSITION`, `EHR_STATUS` and `FOLDER` that has a
    /// later version, with the columns of the EHR its status sets; returns how
    /// many moved.
    ///
    /// An object whose move is refused is logged by its container, and the next
    /// start tries it again; every other one is moved.
    ///
    /// # Errors
    /// The clinical store does not answer, at any object: no replica serves while
    /// one may stand at an earlier version.
    pub async fn point_records_at_latest(&self) -> Result<usize, ServiceError> {
        let behind = behind_latest(&mut *acquire(&self.pool).await?).await?;
        let (statuses, objects): (Vec<Behind>, Vec<Behind>) = behind
            .into_iter()
            .partition(|object| object.status_of.is_some());
        let mut moved = 0;
        for batch in objects.chunks(BATCH) {
            let ids: Vec<VoId> = batch.iter().map(|object| object.vo_id).collect();
            match self.point_records(&ids, None).await {
                Ok(count) => moved += count,
                Err(error) if store_failed(&error) => return Err(error),
                Err(_) => {
                    // One object of the batch is refused: each is tried alone, which names it.
                    for id in ids {
                        moved += self.point_record(id, None).await?;
                    }
                }
            }
        }
        for status in statuses {
            moved += self.point_record(status.vo_id, status.status_of).await?;
        }
        if moved > 0 {
            tracing::info!(
                objects = moved,
                "brought compositions, statuses and folders to their latest version"
            );
        }
        Ok(moved)
    }

    /// [`Self::point_records`] of one object, whose refusal is logged.
    ///
    /// # Errors
    /// The clinical store does not answer.
    async fn point_record(
        &self,
        object: VoId,
        status_of: Option<EhrId>,
    ) -> Result<usize, ServiceError> {
        match self.point_records(&[object], status_of).await {
            Err(error) if !store_failed(&error) => {
                tracing::error!(
                    %object,
                    error = %crate::error::ErrorChain::new(&error),
                    "an object's head could not be brought to its latest version: the next start \
                     tries it again"
                );
                Ok(0)
            }
            outcome => outcome,
        }
    }

    /// Moves the heads of `objects` in one transaction, and the columns of the EHR
    /// `status_of` whose `EHR_STATUS` they are; returns how many moved.
    async fn point_records(
        &self,
        objects: &[VoId],
        status_of: Option<EhrId>,
    ) -> Result<usize, ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let before = named_by_heads(&mut tx, objects).await?;
        sync_heads(&mut tx, objects).await?;
        let after = named_by_heads(&mut tx, objects).await?;
        let moved = before.iter().filter(|head| !after.contains(head)).count();
        if moved == 0 {
            return Ok(0);
        }
        if let Some(ehr_id) = status_of {
            self.resync_promoted_columns(&mut tx, ehr_id).await?;
        }
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(moved)
    }
}
