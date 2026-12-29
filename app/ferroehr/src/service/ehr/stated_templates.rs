// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Brings each stored composition whose rows name no template to the one it
//! states, at every start.
//!
//! The access decision on an object, the access condition of a query and the
//! update of a composition compare the template its rows name. An import of an
//! earlier release candidate leaves it out, and a replica of one can do so while
//! it runs beside this server. The database lists each such object
//! (`clinical/0034_stated_template_name.sql`), so a start reads the list and no
//! stored version. No openEHR spec governs an upgrade: our own design.

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::template_repo::provision_held_templates;
use crate::storage::version_repo::stated_template::{Filled, fill_template, without_template};

/// The compositions one transaction fills, so a commit to one of them waits for a
/// moment only.
const BATCH: i64 = 200;

impl FerroEhrService {
    /// Fills the template of every listed version of a composition whose content
    /// states one and whose rows name none, and of the head rows; returns how many
    /// versions it filled.
    ///
    /// Each batch takes its objects off the list as it commits, so a start that
    /// stops part way is gone on with by the next one.
    ///
    /// # Errors
    /// The store does not answer: no replica serves while an access rule on a
    /// template may not cover a composition.
    pub async fn fill_stated_templates(&self) -> Result<u64, ServiceError> {
        provision_held_templates(&mut *acquire(&self.pool).await?).await?;
        let mut all = Filled::default();
        loop {
            let objects = without_template(&mut *acquire(&self.pool).await?, BATCH).await?;
            if objects.is_empty() {
                break;
            }
            let mut conn = self.recorded_conn(&self.pool).await?;
            let mut tx = conn.begin().await.map_err(StorageError::from)?;
            let filled = fill_template(&mut tx, &objects).await?;
            self.commit_act_recorded(tx, Vec::new()).await?;
            all.versions += filled.versions;
            all.too_long += filled.too_long;
        }
        if all.versions > 0 {
            tracing::info!(
                versions = all.versions,
                "filled the template of stored compositions whose rows named none"
            );
        }
        if all.too_long > 0 {
            tracing::warn!(
                versions = all.too_long,
                "stored compositions state a template name longer than the store keeps; no \
                 access rule on a template covers them"
            );
        }
        Ok(all.versions)
    }
}
