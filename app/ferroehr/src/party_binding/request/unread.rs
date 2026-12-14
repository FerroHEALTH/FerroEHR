// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit with no gate read and the party store's revisions (#7658).
//!
//! Its guarded statement reads them through the door and proves the copies
//! the ride decided on current, as [`super::write_held`] judges a gate
//! read's. No openEHR spec governs the copies: our own design.

use std::sync::Arc;

use super::{DECIDED, Held, RIDE, Ride};
use crate::db::snapshot::Snapshot;

/// What a commit with no gate read requires of the party store's revisions.
///
/// Its guarded statement reads them through the door and holds them to the
/// proving form of the condition [`super::write_held`] judges a gate read's
/// revisions by.
#[derive(Debug, Clone)]
pub struct RideProof {
    /// The snapshot the facts copy held when the ride began, which the door
    /// judges the caller facts against; `None` before its first read.
    pub held: Option<Arc<Snapshot>>,
    /// The xmin of the grants copy's snapshot, below which the newest grant
    /// stamp proves the copy current; `None` when the run took no grants copy.
    pub grants_below: Option<i64>,
    /// Whether the run decided on the facts copy, so no caller facts stamp
    /// may exist that [`Self::held`] did not see.
    pub facts: bool,
    /// The xmin of the lookup copy's snapshot, below which the newest binding
    /// stamp proves the lookups current; `None` when the run took none.
    pub bindings_below: Option<i64>,
}

/// How a commit of the running request that reads no gate read stands to
/// the party store's revisions.
#[derive(Debug, Clone)]
pub enum Unread {
    /// It rides no run whose copies a commit is judged by, or took none.
    Outside,
    /// A statement read the revisions already, which [`super::write_held`]
    /// judges.
    Read,
    /// Its guarded statement reads them and requires this of them.
    Proof(RideProof),
    /// Its copies cannot be judged that way, so it reads a gate read.
    Unproven,
}

/// How a commit of the running request that reads no gate read stands to
/// the party store's revisions ([`Unread`]).
#[must_use]
pub fn unread() -> Unread {
    RIDE.try_with(|ride| {
        if !ride.writes {
            return Unread::Outside;
        }
        if ride.read.borrow().is_some() {
            return Unread::Read;
        }
        let held = ride.held.borrow();
        if !held.any() {
            return Unread::Outside;
        }
        proof(ride, &held).map_or(Unread::Unproven, Unread::Proof)
    })
    .unwrap_or(Unread::Outside)
}

/// The proving form of `held`, the copies `ride` decided on, as
/// [`Held::covers`] judges a read found by the door; `None` where a copy
/// holds no snapshot to judge it by.
fn proof(ride: &Ride, held: &Held) -> Option<RideProof> {
    let door = ride.door.as_ref();
    let xmin = |snapshot: Option<&Snapshot>| {
        snapshot.and_then(|snapshot| i64::try_from(snapshot.xmin()).ok())
    };
    let grants_below = match held.grants.as_deref() {
        Some(grants) => Some(xmin(grants.snapshot.as_deref())?),
        None => None,
    };
    let facts = match &held.facts {
        Some(facts) => {
            let seen = door.is_some_and(|door| {
                door.snapshot.is_some()
                    && facts.snapshot.is_some()
                    && facts.generation >= door.generation
            });
            seen.then_some(true)?
        }
        None => false,
    };
    let bindings_below = if held.took_lookups() {
        Some(xmin(ride.bindings.as_deref()?.snapshot.as_deref())?)
    } else {
        None
    };
    Some(RideProof {
        held: door.and_then(|door| door.snapshot.clone()),
        grants_below,
        facts,
        bindings_below,
    })
}

/// Notes that the running ride's commit, judged on its copies alone, wrote
/// under a statement that proved them held, so the run is the answer, as one
/// [`super::write_held`] judged.
pub fn write_proven() {
    // NOTE: tokio LocalKey::try_with, outside a ride no commit is judged.
    let _outside = RIDE.try_with(|ride| ride.checked.set(true));
}

/// The parties the running request's decisions read the party copies by,
/// whose fences its writes check; empty outside a request.
#[must_use]
pub fn decided_parties() -> Vec<uuid::Uuid> {
    DECIDED
        .try_with(|decided| {
            decided
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .parties
                .iter()
                .copied()
                .collect()
        })
        .unwrap_or_default()
}
