// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Fills the root archetype of each head row that names none, once per store.
//!
//! The access condition of a query and the access decision on an object compare
//! the root archetype the head row names. The archive load of a release candidate
//! before 6.0.0-rc18 writes a head row without it. The migrations
//! `clinical/0029_head_archetype_fill.sql` and `party/0031_head_archetype_fill.sql`
//! leave the step open in a store that holds such a row, and the start runs it.
//! No openEHR spec governs an upgrade: our own design.

use sqlx::PgPool;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::version_repo::head_archetype::{Step, fill_archetype, without_archetype};

/// The head rows one transaction fills, so a commit to one of those objects waits
/// for a moment only.
const BATCH: u8 = 200;

impl FerroEhrService {
    /// Fills the root archetype of every head row whose version has content and that
    /// names none, in each store whose migration left the step open; returns how
    /// many it filled.
    ///
    /// A start that stops part way leaves the step open, and the next one goes on.
    ///
    /// # Errors
    /// A store does not answer: no replica serves while an access rule on an
    /// archetype may pass over an object.
    pub async fn fill_head_archetypes(&self) -> Result<u64, ServiceError> {
        let clinical = self.fill_archetypes_of(&self.pool, Step::Clinical).await?;
        let party = self
            .fill_archetypes_of(&self.demographic_pool, Step::Party)
            .await?;
        let filled = clinical + party;
        if filled > 0 {
            tracing::info!(
                objects = filled,
                "filled the root archetype of head rows that named none"
            );
        }
        Ok(filled)
    }

    /// [`Self::fill_head_archetypes`] of the store behind `pool`, whose step is `step`.
    async fn fill_archetypes_of(&self, pool: &PgPool, step: Step) -> Result<u64, ServiceError> {
        if !step.open(&mut *acquire(pool).await?).await? {
            return Ok(0);
        }
        let mut filled = 0;
        let mut after = VoId(Uuid::nil());
        loop {
            let objects =
                without_archetype(&mut *acquire(pool).await?, after, i64::from(BATCH)).await?;
            let Some(&last) = objects.last() else {
                break;
            };
            let mut conn = self.recorded_conn(pool).await?;
            let mut tx = conn.begin().await.map_err(StorageError::from)?;
            filled += fill_archetype(&mut tx, &objects).await?;
            self.commit_act_recorded(tx, Vec::new()).await?;
            after = last;
        }
        step.close(&mut *acquire(pool).await?).await?;
        Ok(filled)
    }
}
