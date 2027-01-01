// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What whoever sets a mark on a document that was moved to another record is told (#8907).
//!
//! A restriction, a hold from disposal and a hold on the patient's own access stay on the
//! document they name, for its earlier versions. The copy does not get them. No openEHR spec
//! governs it: our own design.

use crate::access_eval::condition::current;
use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::Item;
use crate::db::acquire::acquire;
use crate::error::{ErrorChain, ServiceError};
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::ehr_repo::restriction_and_revision;
use crate::storage::marked_after_move::Copied;

/// The document a mark was set on was moved, and its copy does not have the mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedAway {
    /// The version it became; `None` for a caller who may not read the record it is in.
    pub version_uid: Option<String>,
}

impl FerroEhrService {
    /// What the running request is told of `copied`, once its act on the document is
    /// committed.
    ///
    /// An access check that does not answer leaves the copy out: the act stands, and an
    /// error would have the caller repeat it.
    pub(super) async fn told_of_copy(&self, copied: Option<Copied>) -> Option<MovedAway> {
        let copied = copied?;
        let admitted = self.opens_to_request(copied.ehr_id).await;
        let admitted = admitted.unwrap_or_else(|error| {
            tracing::warn!(
                error = %ErrorChain::new(&error),
                "whether a caller may read the record a document was moved to could not be \
                 judged, so they are told of the move alone"
            );
            false
        });
        Some(MovedAway {
            version_uid: admitted.then_some(copied.version_uid),
        })
    }

    /// Whether the running request may read the record `ehr_id`, judged on the settings the
    /// store holds; never while the whole of it is restricted.
    async fn opens_to_request(&self, ehr_id: EhrId) -> Result<bool, ServiceError> {
        let held = {
            let mut conn = acquire(&self.pool).await?;
            restriction_and_revision(&mut conn, ehr_id).await?
        };
        let Some((false, revision)) = held else {
            return Ok(false);
        };
        let Some(access) = current() else {
            return Ok(true);
        };
        self.ehr_verdict(&access, ehr_id).await?;
        let verdict = self.ehr_verdict_at(&access, ehr_id, &revision).await?;
        Ok(verdict.answer(&Item::Ehr).outcome == Outcome::Admit)
    }
}
