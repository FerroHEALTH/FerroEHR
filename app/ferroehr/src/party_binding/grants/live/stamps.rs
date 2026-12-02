// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the grants copy stands against the grant stamps (#6973): the
//! snapshot it was confirmed at, and whether a grant change this process
//! committed began after its last read. No openEHR spec governs the copy: our
//! own design.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};

use super::LiveGrants;
use super::revisions::HeldGrants;
use crate::db::snapshot::Snapshot;

/// The grant changes this process committed, so a copy whose last read began
/// before one reads again before it next rides.
static LOCAL_CHANGES: AtomicU64 = AtomicU64::new(0);

/// Counts a grant change this process committed.
pub(super) fn note_local_change() {
    LOCAL_CHANGES.fetch_add(1, Ordering::AcqRel);
}

/// The grant changes this process committed so far.
pub(super) fn local_changes() -> u64 {
    LOCAL_CHANGES.load(Ordering::Acquire)
}

impl LiveGrants {
    /// Whether no grant change this process committed began after the copy's
    /// last completed read, so a ride may decide on the copy as it stands and
    /// be judged by the stamps after it ran; another process's change is
    /// found by that judgement.
    pub(crate) fn read_after_local_changes(&self) -> bool {
        self.read_local.load(Ordering::Acquire) == local_changes()
    }

    /// Notes that a read of the copy that began when [`local_changes`] stood
    /// at `local` found it current or brought it there.
    pub(super) fn read_at_local(&self, local: u64) {
        self.read_local.store(local, Ordering::Release);
    }

    /// Moves the grants copy to `snapshot`, under which no grant stamp was
    /// unseen by the snapshot it held: every grant change `snapshot` saw is in
    /// the rows held. Called under `installing` only.
    pub(super) fn confirm_grants(&self, snapshot: Arc<Snapshot>) {
        let mut at = self
            .grants_at
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *at = Arc::new(HeldGrants {
            generation: at.generation.saturating_add(1),
            snapshot: Some(snapshot),
        });
    }
}
