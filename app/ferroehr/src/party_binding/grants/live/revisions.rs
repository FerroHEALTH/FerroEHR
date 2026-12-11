// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether [`LiveGrants`] holds the revisions in force in the store.
//!
//! A replica learns of a grant change another one committed from its stamp
//! (#6973) and of a caller facts change from its stamp too (#6074); neither
//! sends a notification. A decision that care admits compares the revisions it
//! was judged under with the store's first, so a removal another replica
//! committed is never read from an older copy (#5806). No openEHR spec governs
//! the copy: our own design.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{GrantsUnavailable, LiveGrants};
use crate::db::snapshot::Snapshot;
use crate::party_binding::live::{Change, HeldBindings};

/// The revisions of the party store: the transaction of the newest grant
/// stamp, and whether the caller facts copy and the lookup copy saw every
/// stamp.
///
/// A read for a writing request also returns its snapshot, which the
/// request's access fences are judged against (#6851); a read through the
/// party door returns none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revisions {
    pub(crate) grants: i64,
    pub(crate) facts: FactsRead,
    pub(crate) bindings: BindingsRead,
    pub(crate) fence: Option<Arc<Snapshot>>,
}

/// What a read of the store's revisions found of the caller facts, against
/// the snapshot the facts copy held when it was asked (`party.facts_behind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactsRead {
    /// The store holds no stamp the copy's snapshot of `generation` did not
    /// see.
    Seen {
        /// The install of the copy that was asked.
        generation: u64,
    },
    /// It holds one, or the copy held no snapshot: a copy holds the facts once
    /// it installed a read started after the facts reads numbered up to
    /// `after`, which began after this read returned, and never when `after`
    /// is unknown.
    Behind {
        /// The facts reads the copy had started when this read returned.
        after: Option<u64>,
    },
}

/// What a read of the store's revisions found of the binding stamps, against
/// the snapshot the lookup copy held when it was asked
/// (`party.binding_changes`, `party.binding_newest`, #6875).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingsRead {
    /// The read was given no lookup copy, so it judged no stamp; it carries
    /// the transaction of the newest stamp, which a copy judges against its
    /// own snapshot (`stamps_read`).
    Unread {
        /// `party.binding_newest()` as the read found it.
        newest_stamp: i64,
    },
    /// The store holds no stamp the copy's snapshot did not see: the newest
    /// stamp lies below its xmin.
    Seen,
    /// An exact read of the stamps under `snapshot` found none the copy at
    /// `generation` did not see, so the copy may move to `snapshot`.
    Settled {
        /// The snapshot the read saw the stamps under.
        snapshot: Arc<Snapshot>,
        /// The move of the lookup copy that was asked.
        generation: u64,
    },
    /// It holds one, or the copy held no snapshot: the changes the stamps name
    /// and the snapshot of the read, which a read through the party door
    /// leaves unknown, against the copy confirmed at `generation`.
    Behind {
        /// The changes the unseen stamps name.
        changes: Option<Arc<[Change]>>,
        /// The snapshot the read saw them under.
        snapshot: Option<Arc<Snapshot>>,
        /// The move of the lookup copy that was asked.
        generation: u64,
    },
}

impl BindingsRead {
    /// Whether the read proves the lookup copy holds every stamp.
    #[must_use]
    pub(crate) fn proves_current(&self) -> bool {
        matches!(self, Self::Seen | Self::Settled { .. })
    }
}

/// The snapshot the grants copy was loaded or confirmed at, numbered by its
/// moves: the copy reflects every grant change that snapshot saw (#6973).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldGrants {
    /// How many times the copy moved its snapshot.
    pub(crate) generation: u64,
    /// `None` before the copy's first load.
    pub(crate) snapshot: Option<Arc<Snapshot>>,
}

/// Whether `newest_stamp`, the transaction of the newest grant stamp a read
/// found, proves the grants copy at `held` current: it lies below the xmin of
/// the copy's snapshot, since a stamp a snapshot did not see has an xid at or
/// above that xmin (PostgreSQL 19, "Transaction ID and Snapshot Information
/// Functions"); otherwise an exact read of the stamps settles it.
pub(crate) fn grants_proven(held: Option<&HeldGrants>, newest_stamp: i64) -> bool {
    held.and_then(|held| held.snapshot.as_deref())
        .is_some_and(|snapshot| {
            u64::try_from(newest_stamp).is_ok_and(|newest| newest < snapshot.xmin())
        })
}

/// What the newest binding stamp says of the lookup copy at `held`: every
/// stamp seen when it lies below the xmin of the copy's snapshot, since a
/// stamp a snapshot did not see has an xid at or above that xmin (PostgreSQL
/// 19, "Transaction ID and Snapshot Information Functions"); otherwise
/// unproven, which an exact read of the stamps settles.
pub(crate) fn stamps_read(held: Option<&HeldBindings>, newest_stamp: i64) -> BindingsRead {
    match held.and_then(|held| held.snapshot.as_deref()) {
        Some(snapshot)
            if u64::try_from(newest_stamp).is_ok_and(|newest| newest < snapshot.xmin()) =>
        {
            BindingsRead::Seen
        }
        _ => BindingsRead::Behind {
            changes: None,
            snapshot: None,
            generation: held.map_or(0, |held| held.generation),
        },
    }
}

/// What the facts copy holds, which the store's revisions are read against:
/// its snapshot and install, the number of the read it installed, and its
/// count of facts reads started.
#[derive(Debug, Clone)]
pub struct HeldSnapshot {
    pub(crate) generation: u64,
    /// `None` before the copy's first read.
    pub(crate) snapshot: Option<Arc<Snapshot>>,
    /// The number of the read installed; `0` before the first.
    pub(crate) read: u64,
    pub(crate) started: Arc<AtomicU64>,
}

impl HeldSnapshot {
    /// Whether a copy at this install holds every stamp `read` found: the
    /// install asked or a later one when the read found none unseen, and a
    /// read started after `read` returned when it found one.
    pub(crate) fn holds(&self, read: &FactsRead) -> bool {
        match read {
            FactsRead::Seen { generation } => {
                self.snapshot.is_some() && self.generation >= *generation
            }
            FactsRead::Behind { after } => after.is_some_and(|after| self.read > after),
        }
    }

    /// What a read of the store's revisions that just returned found: none
    /// unseen at this install, or a stamp, to be held once a read the copy
    /// starts from now is installed.
    pub(crate) fn found(&self, behind: bool) -> FactsRead {
        if self.snapshot.is_some() && !behind {
            FactsRead::Seen {
                generation: self.generation,
            }
        } else {
            FactsRead::Behind {
                after: Some(self.started.load(Ordering::Acquire)),
            }
        }
    }
}

impl LiveGrants {
    /// How many grant loads the copy installed; `None` before the first.
    #[must_use]
    pub fn installed(&self) -> Option<u64> {
        self.held().install
    }

    /// The snapshot the grants copy was loaded or confirmed at, which a read
    /// of the store's revisions judges the grant stamps against (#6973).
    #[must_use]
    pub fn grants_at(&self) -> Arc<HeldGrants> {
        Arc::clone(
            &self
                .grants_at
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// The snapshot the facts this replica holds were read under; `None`
    /// before its first read.
    #[must_use]
    pub fn facts_snapshot(&self) -> Option<Arc<Snapshot>> {
        self.held_facts().snapshot.clone()
    }

    /// What the facts copy holds, for a read of the store's revisions
    /// ([`crate::party_binding::request`]).
    #[must_use]
    pub fn held_snapshot(&self) -> HeldSnapshot {
        let held = self.held_facts();
        HeldSnapshot {
            generation: held.generation,
            snapshot: held.snapshot.clone(),
            read: held.read,
            started: Arc::clone(&self.facts_started),
        }
    }

    /// The revisions in force in the store when this replica's copy is older
    /// than them, from the indexed read the request makes
    /// ([`crate::party_binding::request`]); `None` when the copy
    /// holds them, or when the request rides and the copy is noted as held
    /// for the ride to be judged by.
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the party store does not answer.
    pub async fn behind(&self) -> Result<Option<Revisions>, GrantsUnavailable> {
        let held = self.held_snapshot();
        // NOTE: our own design (#6320), a ride decides on the copy as it stands and is answered
        // only once the revisions its clinical statement read are the copy's or older.
        let grants = self.grants_at();
        if crate::party_binding::request::riding()
            && held.snapshot.is_some()
            && grants.snapshot.is_some()
            && self.read_after_local_changes()
        {
            tracing::debug!(
                facts_generation = held.generation,
                facts_read = held.read,
                facts_snapshot = held.snapshot.as_deref().map(Snapshot::text),
                grants_generation = grants.generation,
                "a ride decides on the copies as held"
            );
            crate::party_binding::request::held(grants, &held);
            return Ok(None);
        }
        let local = super::stamps::local_changes();
        let store = crate::party_binding::request::revisions(&self.pool, Some(&held), None).await?;
        if let Some(fence) = &store.fence {
            crate::party_binding::request::confirmed(fence);
        }
        let holds = self.holds(&store);
        tracing::debug!(
            newest_grant_xid = store.grants,
            facts = ?store.facts,
            facts_generation = held.generation,
            facts_read = held.read,
            facts_snapshot = held.snapshot.as_deref().map(Snapshot::text),
            holds,
            "the store's revisions judged against the copies"
        );
        if holds {
            self.read_at_local(local);
            return Ok(None);
        }
        Ok(Some(store))
    }

    /// The revisions in force in the store when the copy as it stands now is
    /// older than them, from an indexed read of its own that no earlier read
    /// of the running request serves, so a wait for the copy sees the store
    /// as it is now (#6561).
    ///
    /// # Errors
    /// [`GrantsUnavailable`] when the party store does not answer.
    pub async fn behind_now(&self) -> Result<Option<Revisions>, GrantsUnavailable> {
        let held = self.held_snapshot();
        let mut conn = crate::db::acquire::acquire(&self.pool)
            .await
            .map_err(crate::storage::error::StorageError::from)?;
        let store = crate::party_binding::grants::store::read::revisions(
            &mut conn,
            Some(&held),
            None,
            false,
        )
        .await?;
        Ok((!self.holds(&store)).then_some(store))
    }

    /// Bring the copy to the store's revisions as the request reads them
    /// ([`crate::party_binding::request`]), so the decision that follows
    /// rests on an indexed read of the store (#6048): the rows are read when
    /// the store's revisions are past the copy's; otherwise the copy stands at
    /// the revisions just read. The snapshot of the read that confirmed it is
    /// what the request's writes are judged against, with the fence key and
    /// epoch a writing request reads here when none is held (#6851).
    ///
    /// # Errors
    /// As [`Self::refresh`].
    pub async fn confirm(&self) -> Result<(), GrantsUnavailable> {
        if self.behind().await?.is_some() {
            self.refresh().await?;
        }
        if crate::party_binding::request::writing() {
            self.load_fence().await?;
        }
        Ok(())
    }

    /// Bring the copy to the store's revisions as an indexed read of its own
    /// finds them now ([`Self::behind_now`]), inside a ride too: a decision
    /// that writes, such as creating a `PERSON` at a first login, never rests
    /// on a copy the ride took as it stood (#6973).
    ///
    /// # Errors
    /// As [`Self::refresh`].
    pub async fn confirm_now(&self) -> Result<(), GrantsUnavailable> {
        if self.behind_now().await?.is_some() {
            self.refresh().await?;
        }
        Ok(())
    }

    /// Whether the copy holds at least the revisions `store`: its newest grant
    /// stamp below the xmin of the grants copy's snapshot
    /// (`grants_proven`), and every caller facts stamp it found.
    #[must_use]
    pub fn holds(&self, store: &Revisions) -> bool {
        grants_proven(Some(&self.grants_at()), store.grants) && self.facts_hold(&store.facts)
    }

    /// Reads the copy again ([`Self::refresh`]) and says whether it then
    /// holds `store`, a read of the store's revisions made before this call.
    /// A refresh brings the grants copy to a snapshot taken after it began,
    /// proven by its own read's newest stamp, confirmed by an exact read or
    /// loaded, which sees every grant change `store` saw (#6973); so only the
    /// facts copy is judged against `store`.
    ///
    /// # Errors
    /// As [`Self::refresh`].
    pub(crate) async fn refreshed_holds(
        &self,
        store: &Revisions,
    ) -> Result<bool, GrantsUnavailable> {
        #[cfg(test)]
        if self.held_back.load(Ordering::Acquire) {
            return Ok(self.holds(store));
        }
        self.refresh().await?;
        Ok(self.facts_hold(&store.facts))
    }

    /// Whether the facts copy holds every stamp `read` found
    /// ([`HeldSnapshot::holds`]); never before its first read.
    pub(crate) fn facts_hold(&self, read: &FactsRead) -> bool {
        self.held_snapshot().holds(read)
    }
}

#[cfg(test)]
impl LiveGrants {
    /// Hold every later read of the copy back, as a store that keeps moving
    /// past each read would.
    pub(crate) fn hold_back(&self) {
        self.held_back.store(true, Ordering::Release);
    }
}
