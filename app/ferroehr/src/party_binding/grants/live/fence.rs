// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fence key and epoch this replica judges its writes with
//! (#6851): read on the party pool the first time a writing request
//! confirms its copies, before it holds a clinical connection, and read
//! again after a commit found the epoch moved. No openEHR spec governs the
//! copies or their fences: our own design.

use std::sync::{Arc, PoisonError};

use super::LiveGrants;
use crate::db::acquire::acquire;
use crate::party_binding::fence::{self, FenceState};
use crate::storage::error::StorageError;

impl LiveGrants {
    /// The fence key and epoch held; `None` before the first read and after
    /// [`Self::forget_fence`].
    #[must_use]
    pub fn fence_state(&self) -> Option<Arc<FenceState>> {
        self.fence
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The fence key and epoch, read on the party pool when none is held.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or holds no
    /// key; nothing is held then.
    pub async fn load_fence(&self) -> Result<Arc<FenceState>, StorageError> {
        if let Some(held) = self.fence_state() {
            return Ok(held);
        }
        let state = Arc::new(fence::state(&mut *acquire(&self.pool).await?).await?);
        *self.fence.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&state));
        Ok(state)
    }

    /// Drops the fence key and epoch held, so the next writing request reads
    /// them again: a commit found the sentinel in another epoch.
    pub fn forget_fence(&self) {
        *self.fence.write().unwrap_or_else(PoisonError::into_inner) = None;
    }
}
