// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fence key and epoch this replica judges its writes with
//! (#6851): read on the party pool the first time a writing request
//! confirms its copies, before it holds a clinical connection, and read
//! again after a commit found the epoch moved. No openEHR spec governs the
//! copies or their fences: our own design.

use std::sync::atomic::Ordering;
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

    /// The fence key and epoch, read on the party pool when none is held,
    /// and kept only when no forget came while it was read; otherwise read
    /// again, and after three reads used for this request alone.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or holds no
    /// key; nothing is held then.
    pub async fn load_fence(&self) -> Result<Arc<FenceState>, StorageError> {
        if let Some(held) = self.fence_state() {
            return Ok(held);
        }
        let mut read = 0;
        loop {
            let forgets = self.fence_forgets.load(Ordering::Acquire);
            let state = Arc::new(fence::state(&mut *acquire(&self.pool).await?).await?);
            if let Some(step) = self.after_fence_read.get() {
                step().await;
            }
            read += 1;
            let mut held = self.fence.write().unwrap_or_else(PoisonError::into_inner);
            if self.fence_forgets.load(Ordering::Acquire) == forgets {
                *held = Some(Arc::clone(&state));
                return Ok(state);
            }
            if read == 3 {
                return Ok(state);
            }
        }
    }

    /// Drops the fence key and epoch held, so the next writing request reads
    /// them again: a commit found the sentinel in another epoch.
    pub fn forget_fence(&self) {
        let mut held = self.fence.write().unwrap_or_else(PoisonError::into_inner);
        *held = None;
        self.fence_forgets.fetch_add(1, Ordering::AcqRel);
    }

    /// Runs `step` between each fence read and its keeping (#6851), once
    /// set: a test forgets the key there.
    pub(crate) fn set_after_fence_read(&self, step: crate::service::seams::Step) {
        // NOTE: std OnceLock::set, a second seam keeps the first.
        match self.after_fence_read.set(step) {
            Ok(()) | Err(_) => {}
        }
    }
}
