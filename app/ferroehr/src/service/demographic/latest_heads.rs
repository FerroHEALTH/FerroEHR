// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Brings each party's head row, and what is derived from it, to the version of
//! the party that was added last.
//!
//! The head of a party is its latest version, on the trunk or a branch (RM common
//! `VERSIONED_OBJECT.latest_version`; [`crate::versioning::latest`]). A
//! replica of a release that names the latest of the trunk can leave another head.
//! So every start, and `ferroehr party-binding refill`, looks for a party
//! with a later version than its head and moves it. No openEHR spec governs an
//! upgrade: our own design.

use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::version_repo::import::sync_heads;
use crate::versioning::Kind;

impl FerroEhrService {
    /// Moves the head of every party that has a later version, with its grants,
    /// its side-table rows and its reverse relationships; returns how many moved.
    ///
    /// A party whose move is refused is logged by its container, and the next
    /// start tries it again; every other one is moved.
    ///
    /// # Errors
    /// The party store or the access policy does not answer, at any
    /// party: no replica serves while one may stand at an earlier version.
    pub async fn point_heads_at_latest(&self) -> Result<usize, ServiceError> {
        let behind: Vec<(Uuid, String)> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_as(
                "SELECT vo_id, kind FROM vo_head \
                 WHERE head_sys_version <> trunk_head_sys_version ORDER BY vo_id",
            )
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?
        };
        if behind.is_empty() {
            return Ok(0);
        }
        // A care relationship is judged against the policy in force.
        self.read_access_policy().await?;
        let mut moved = 0;
        for (party, kind) in behind {
            let Some(kind) = Kind::from_type(&kind) else {
                continue;
            };
            match self.point_head(VoId(party), kind).await {
                Ok(true) => moved += 1,
                Ok(false) => {}
                Err(error) if store_failed(&error) => return Err(error),
                Err(error) => tracing::error!(
                    %party,
                    error = %crate::error::ErrorChain::new(&error),
                    "a party's head could not be brought to its latest version: the next start \
                     tries it again"
                ),
            }
        }
        if moved > 0 {
            tracing::info!(
                parties = moved,
                "brought party heads to their latest version"
            );
        }
        Ok(moved)
    }

    /// Moves the head of `party`; `false` when it was at the latest version.
    async fn point_head(&self, party: VoId, kind: Kind) -> Result<bool, ServiceError> {
        const HEAD: &str = "SELECT trunk_head_sys_version FROM vo_head WHERE vo_id = $1";
        let ctx = self.signing_ctx();
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let before: Option<i32> = sqlx::query_scalar(HEAD)
            .bind(party)
            .fetch_one(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        sync_heads(&mut tx, &[party]).await?;
        let after: Option<i32> = sqlx::query_scalar(HEAD)
            .bind(party)
            .fetch_one(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        if before == after {
            return Ok(false);
        }
        crate::party_binding::store::reindex_stored(
            &mut tx,
            ctx.binding,
            &ctx.access_policy,
            kind,
            party,
        )
        .await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(true)
    }
}

/// Whether `error` says the store did not answer or run a statement, and nothing
/// of one party: a row a constraint refuses, or a body that does not read, is that
/// party's own.
pub(in crate::service) fn store_failed(error: &ServiceError) -> bool {
    match error {
        ServiceError::Overloaded(_) | ServiceError::Storage(StorageError::Acquire(_)) => true,
        ServiceError::Storage(StorageError::Database(cause)) => cause
            .as_database_error()
            .is_none_or(|refused| refused.constraint().is_none()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_that_does_not_answer_is_no_fault_of_a_party() {
        let failed = |error: StorageError| store_failed(&ServiceError::Storage(error));
        assert!(failed(StorageError::Database(sqlx::Error::PoolTimedOut)));
        assert!(!failed(StorageError::InvalidRows("a party".to_owned())));
        assert!(!store_failed(&ServiceError::exception("a party")));
    }
}
