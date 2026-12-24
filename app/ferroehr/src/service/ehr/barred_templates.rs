// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored templates the access policy keeps the caller from writing.
//!
//! No openEHR spec governs this: our own design (#8288).

use uuid::Uuid;

use crate::access_eval::condition::current;
use crate::access_eval::scope::Object;
use crate::error::ServiceError;
use crate::service::FerroEhrService;

impl FerroEhrService {
    /// The ids of the stored templates whose compositions the policy's rules
    /// keep the caller from writing on every record, in the store's order;
    /// empty outside a request.
    ///
    /// # Errors
    /// [`ServiceError`] when the stored templates cannot be read.
    pub async fn barred_templates(&self) -> Result<Vec<String>, ServiceError> {
        let Some(access) = current() else {
            return Ok(Vec::new());
        };
        let Some(barred) = access.barred_writes() else {
            return Ok(Vec::new());
        };
        let stored = crate::storage::template_repo::list_templates(&self.pool).await?;
        // A composition written now comes from this system and is in no episode.
        let origins = [self.system_id().to_owned()];
        Ok(stored
            .into_iter()
            .filter(|row| {
                barred.holds(Object {
                    vo_id: Uuid::nil(),
                    template: Some(&row.template_id),
                    archetype: row.root_archetype.as_deref(),
                    origins: Some(&origins),
                    recorded: Some(access.now()),
                    episodes: Some(&[]),
                })
            })
            .map(|row| row.template_id)
            .collect())
    }
}
