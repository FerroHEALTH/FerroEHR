// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party store's revisions as one request reads them (#6048).
//!
//! Every fact of the party store a decision rests on is held in a copy this
//! replica keeps: the binding lookups, the grants and the caller facts. No
//! change of one notifies a replica (#6074, #6972, #6973), so each copy is
//! taken only
//! once the request has read the store's revisions and found the copy at
//! them. A request reads them once, in one indexed read on
//! a connection of its own, at the first decision that needs them, and its
//! later decisions take the same read; outside a request every caller reads
//! them itself.
//!
//! A request may instead [`ride`] (#6320): where the party domain shares the
//! clinical database, its clinical statement reads the store's revisions
//! through the one function `party_door.party_revisions(held)`, which judges
//! the caller facts against the snapshot the facts copy held when the ride
//! began (`party.facts_behind`, #6074), so the request is
//! decided on the copies as they stand, each copy noting what it holds
//! (`held`, `held_binding`), and its answer leaves only once those cover
//! the revisions a statement read (`observe`), or, when none read them, one
//! indexed read finds. A run the store overtook leaves nothing: what it would
//! have counted waits in [`defer`] and goes with it. A commit rides too
//! (#6838): its gate read selects the revisions and the snapshot its fences
//! are checked against, and [`write_held`] judges the copies before its
//! guarded statement, so a run that wrote is always the answer. No openEHR
//! spec governs the copies: our own design.

use std::cell::{Cell, RefCell};
use std::future::Future;

use sqlx::PgPool;
use tokio::sync::OnceCell;

use std::sync::Arc;

use crate::db::acquire::acquire;
use crate::db::snapshot::Snapshot;
use crate::party_binding::grants::live::revisions::{
    BindingsRead, FactsRead, HeldGrants, HeldSnapshot, Revisions, grants_proven, stamps_read,
};
use crate::party_binding::grants::store;
use crate::party_binding::live::{Change, HeldBindings, LiveBindings, Taken};
use crate::storage::error::StorageError;

pub mod unread;

tokio::task_local! {
    /// The revisions the running request read; empty until its first read.
    static READ: OnceCell<Revisions>;
    /// The fence revision the running request's copies were confirmed at
    /// and the parties it read them by, which its decisions rest on.
    static DECIDED: std::sync::Mutex<Decided>;
    /// Whether the running request may write, so its read of the store's
    /// revisions takes the fence revision too.
    static WRITES: bool;
    /// The running ride: what the copies held and what the store's
    /// revisions were read as.
    static RIDE: Ride;
}

/// A counter increment held back until the run it belongs to is answered.
type Deferred = Box<dyn FnOnce() + Send>;

/// What one ride's run left.
#[derive(Default)]
struct Ride {
    held: RefCell<Held>,
    observed: RefCell<Option<Revisions>>,
    read: RefCell<Option<Revisions>>,
    /// The snapshot the facts copy held when the ride began, which its door
    /// reads judge the caller facts against.
    door: Option<HeldSnapshot>,
    /// The snapshot the lookup copy was confirmed at when the ride began,
    /// which its door reads judge the binding stamps against.
    bindings: Option<Arc<HeldBindings>>,
    /// The lookup copy, which an exact read of the stamps settles.
    copy: Option<Arc<LiveBindings>>,
    op: Cell<Option<&'static str>>,
    deferred: RefCell<Vec<Deferred>>,
    /// Whether the run may commit, so its decision notes the parties it read
    /// and is judged before the commit's guarded statement.
    writes: bool,
    /// Whether [`write_held`] judged the copies held before a commit.
    checked: Cell<bool>,
    /// Whether [`write_held`] found the copies behind, so the run is dropped.
    overtaken: Cell<bool>,
}

/// The least revisions the copies a ride decided on held; `None` where it
/// took no copy.
#[derive(Debug, Clone, Default)]
struct Held {
    /// The oldest snapshot of the grants copy it decided on.
    grants: Option<Arc<HeldGrants>>,
    facts: Option<HeldSnapshot>,
    /// The binding lookups it took: the first, and any after it, kept apart
    /// so a ride that takes one allocates nothing for them.
    taken: Option<Taken>,
    more_taken: Vec<Taken>,
}

impl Held {
    /// Whether the copies held every change up to `store`.
    fn covers(&self, store: &Revisions) -> bool {
        self.grants_proven(store) && self.facts_cover(store) && self.bindings_proven(store)
    }

    /// Whether the newest grant stamp of `store` proves the grants copy the
    /// run decided on current, or it decided on none.
    fn grants_proven(&self, store: &Revisions) -> bool {
        self.grants
            .as_deref()
            .is_none_or(|held| grants_proven(Some(held), store.grants))
    }

    /// Whether the binding stamps of `store` prove the lookups the run took
    /// current, or it took none.
    fn bindings_proven(&self, store: &Revisions) -> bool {
        !self.took_lookups() || store.bindings.proves_current()
    }

    /// Whether the facts copy the run decided on held every facts stamp
    /// `store` found.
    fn facts_cover(&self, store: &Revisions) -> bool {
        self.facts
            .as_ref()
            .is_none_or(|held| held.holds(&store.facts))
    }

    /// Whether the run took any copy.
    fn any(&self) -> bool {
        self.grants.is_some() || self.facts.is_some() || self.took_lookups()
    }

    /// Whether the run took a binding lookup.
    fn took_lookups(&self) -> bool {
        self.taken.is_some()
    }

    /// Whether any of `changes` reaches a lookup the run took.
    fn lookups_reached_by(&self, changes: &[Change]) -> bool {
        self.taken
            .iter()
            .chain(&self.more_taken)
            .any(|taken| taken.reached_by(changes))
    }
}

/// What a door read found against the ride's starting install `door`.
fn door_read(door: Option<&HeldSnapshot>, behind: bool) -> FactsRead {
    door.map_or(FactsRead::Behind { after: None }, |door| door.found(behind))
}

/// What two reads of the facts within one ride require together. Every
/// door read is judged against the install the ride began at, which every
/// copy it decided on is no older than, so one that found a stamp unseen
/// decides, and of two such, the later.
fn newer(seen: FactsRead, store: FactsRead) -> FactsRead {
    match (seen, store) {
        (FactsRead::Seen { generation: a }, FactsRead::Seen { generation: b }) => FactsRead::Seen {
            generation: a.max(b),
        },
        (FactsRead::Behind { after: a }, FactsRead::Behind { after: b }) => FactsRead::Behind {
            after: a.zip(b).map(|(a, b)| a.max(b)),
        },
        (behind @ FactsRead::Behind { .. }, FactsRead::Seen { .. })
        | (FactsRead::Seen { .. }, behind @ FactsRead::Behind { .. }) => behind,
    }
}

/// What two reads of the binding stamps within one ride require together: one
/// that found a stamp unseen decides.
fn newer_bindings(seen: BindingsRead, store: BindingsRead) -> BindingsRead {
    match (seen, store) {
        (seen, store) if seen.proves_current() => store,
        (seen, _) => seen,
    }
}

/// What a ride's run comes to.
#[must_use = "a run the store overtook must not be answered"]
pub struct Ridden {
    held: Held,
    /// The snapshot the lookup copy was confirmed at when the ride began.
    bindings: Option<Arc<HeldBindings>>,
    /// The lookup copy.
    copy: Option<Arc<LiveBindings>>,
    reference: Option<Revisions>,
    op: Option<&'static str>,
    deferred: Vec<Deferred>,
    checked: bool,
    overtaken: bool,
}

impl std::fmt::Debug for Ridden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ridden")
            .field("held", &self.held)
            .field("bindings", &self.bindings)
            .field("copy", &self.copy.is_some())
            .field("reference", &self.reference)
            .field("op", &self.op)
            .field("deferred", &self.deferred.len())
            .field("checked", &self.checked)
            .field("overtaken", &self.overtaken)
            .finish()
    }
}

impl Ridden {
    /// Whether the run may be answered: the copies it decided on held the
    /// revisions its statements read, or, when none read them, the revisions
    /// one indexed read on a connection of `pool` finds now. A run whose
    /// commit [`write_held`] judged is answered as judged. An answered run
    /// counts what it held back.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer that read.
    pub async fn held(mut self, pool: &PgPool) -> Result<bool, StorageError> {
        if self.overtaken {
            tracing::debug!(op = self.op, "a ride's commit found its copies behind");
            return Ok(false);
        }
        // NOTE: our own design (#6838), a run whose copies were judged before its commit is the
        // answer, so a commit that may have written never runs again.
        let held = self.checked
            || judge(
                &self.held,
                self.reference.take(),
                (self.bindings.as_ref(), self.copy.as_ref()),
                pool,
            )
            .await?;
        tracing::debug!(
            op = self.op,
            held,
            judged_before_commit = self.checked,
            facts_generation = self.held.facts.as_ref().map(|facts| facts.generation),
            "a ride's run judged against the store's revisions"
        );
        if held {
            self.count();
        }
        Ok(held)
    }

    /// The operation the run served, when a guarded dispatch named it.
    #[must_use]
    pub fn op(&self) -> Option<&'static str> {
        self.op
    }

    /// Counts what the run held back.
    fn count(self) {
        for deferred in self.deferred {
            deferred();
        }
    }
}

/// `store`, a read of the store's revisions, with a newest binding stamp read
/// without the lookup copy judged against the copy `at` the ride began with.
fn referenced(mut store: Revisions, at: Option<&HeldBindings>) -> Revisions {
    // NOTE: our own design (#6875), a read made before the ride without the lookup copy
    // carries the newest stamp, judged against the copy the ride began with.
    if let BindingsRead::Unread { newest_stamp } = store.bindings {
        store.bindings = stamps_read(at, newest_stamp);
    }
    store
}

/// Whether the copies a run decided on, `held`, held the revisions
/// `reference` its statements read, or, when none read them, the revisions
/// one indexed read on a connection of `pool` finds now, the binding stamps
/// judged against the lookup copy `copy` confirmed at `at`.
async fn judge(
    held: &Held,
    reference: Option<Revisions>,
    (at, copy): (Option<&Arc<HeldBindings>>, Option<&Arc<LiveBindings>>),
    pool: &PgPool,
) -> Result<bool, StorageError> {
    if !held.any() {
        return Ok(true);
    }
    let store = if let Some(store) = reference {
        tracing::debug!(
            facts = ?store.facts,
            newest_grant_xid = store.grants,
            "a ride is judged by the revisions its statements read"
        );
        referenced(store, at.map(Arc::as_ref))
    } else {
        let mut conn = acquire(pool).await?;
        store::read::revisions(&mut conn, held.facts.as_ref(), at.map(Arc::as_ref), false).await?
    };
    Ok(held.covers(&store) || settled(copy, at, held, pool, &store).await?)
}

/// Whether the running ride's commit may write (#6838).
///
/// It may when the copies its decision rests on held the revisions a
/// statement of the run read, its gate read's among them. It reads nothing
/// itself, since the commit holds its clinical connection: a run whose copies
/// no read proved held is dropped and runs again from the binding on, nothing
/// written, and the next run reads the party store first. Outside a ride that
/// may commit, it may.
///
/// The verdict stands for the run: a run judged held is the answer whatever
/// it reads after, so a commit that may have written never runs again.
#[must_use]
pub fn write_held() -> bool {
    RIDE.try_with(|ride| {
        if !ride.writes {
            return true;
        }
        let held = ride.held.borrow();
        let reference = ride
            .observed
            .borrow()
            .clone()
            .or_else(|| ride.read.borrow().clone());
        let verdict = !held.any()
            || reference
                .is_some_and(|store| held.covers(&referenced(store, ride.bindings.as_deref())));
        if verdict {
            ride.checked.set(true);
        } else {
            ride.overtaken.set(true);
        }
        verdict
    })
    .unwrap_or(true)
}

/// Whether the grant and binding stamps leave the run's decision standing
/// where the read `store` did not prove the grants copy or the lookup copy
/// current, the facts copy having held `store`. The grants copy the run
/// decided on stands when an exact read on a connection of `pool` finds no
/// grant stamp its snapshot did not see (#6973). A lookup stands when no
/// change the binding stamps name reaches a lookup the run took, which a
/// lookup is judged by on its own (#6048): changes `store` named are judged at
/// once, an unproven read is settled by an exact read of the stamps, and
/// either moves the copy `copy` confirmed at `at`, so the next ride's door
/// read can prove it.
async fn settled(
    copy: Option<&Arc<LiveBindings>>,
    at: Option<&Arc<HeldBindings>>,
    held: &Held,
    pool: &PgPool,
    store: &Revisions,
) -> Result<bool, StorageError> {
    if !held.facts_cover(store) {
        return Ok(false);
    }
    if !held.grants_proven(store) {
        let mut conn = acquire(pool).await?;
        let snapshot = held.grants.as_deref().and_then(|at| at.snapshot.as_deref());
        let (unseen, _read) = store::read::grants_unseen(&mut conn, snapshot).await?;
        if unseen {
            return Ok(false);
        }
    }
    if held.bindings_proven(store) {
        return Ok(true);
    }
    let (Some(copy), Some(at)) = (copy, at) else {
        return Ok(false);
    };
    let found = if let BindingsRead::Behind {
        changes: None,
        snapshot: None,
        ..
    } = store.bindings
    {
        let mut conn = acquire(pool).await?;
        let exact = store::read::revisions(&mut conn, held.facts.as_ref(), Some(at), true).await?;
        drop(conn);
        copy.settle(&exact.bindings, exact.fence.as_ref(), at.generation)
            .await;
        exact.bindings
    } else {
        copy.settle(&store.bindings, None, at.generation).await;
        store.bindings.clone()
    };
    Ok(match &found {
        BindingsRead::Behind {
            changes: Some(changes),
            ..
        } => !held.lookups_reached_by(changes),
        read => read.proves_current(),
    })
}

/// Runs `fut` as a ride: the copies decide as they stand.
///
/// The store's revisions are taken from the statements that read them, the
/// caller facts judged against `door`, the snapshot the facts copy holds as
/// it begins, and the binding stamps against the snapshot the lookup copy
/// `copy` is confirmed at as it begins. A ride that `writes` may commit, once
/// [`write_held`] judged its copies. Inside a [`scope`] only.
pub async fn ride<F: Future>(
    door: Option<HeldSnapshot>,
    copy: Option<Arc<LiveBindings>>,
    writes: bool,
    fut: F,
) -> (F::Output, Ridden) {
    // NOTE: our own design (#6320), revisions the request read before its ride (the token's
    // standing) are what its copies are judged by, and no statement of the ride reads them again.
    let ride = Ride {
        read: RefCell::new(READ.try_with(|read| read.get().cloned()).ok().flatten()),
        door,
        bindings: copy.as_ref().map(|copy| copy.confirmed_at()),
        copy,
        writes,
        ..Ride::default()
    };
    RIDE.scope(ride, async move {
        let output = fut.await;
        let ridden = RIDE.with(|ride| {
            let observed = ride.observed.take();
            Ridden {
                held: ride.held.take(),
                bindings: ride.bindings.clone(),
                copy: ride.copy.clone(),
                reference: observed.or_else(|| ride.read.take()),
                op: ride.op.get(),
                deferred: ride.deferred.take(),
                checked: ride.checked.get(),
                overtaken: ride.overtaken.get(),
            }
        });
        (output, ridden)
    })
    .await
}

/// Whether the running request rides, so its clinical statement reads the
/// party store's revisions through `party_door.party_revisions(held)`.
#[must_use]
pub fn riding() -> bool {
    RIDE.try_with(|_| ()).is_ok()
}

/// Whether a statement of the running request selects the party store's
/// revisions through `party_door.party_revisions(held)`: it rides and has not
/// read them yet.
#[must_use]
pub fn reads_door() -> bool {
    RIDE.try_with(|ride| ride.read.borrow().is_none())
        .unwrap_or(false)
}

/// Whether the running request's commit gate read selects the party store's
/// revisions and its snapshot (#6838): it rides, may commit, and no statement
/// read the revisions before.
#[must_use]
pub fn gate_reads_door() -> bool {
    RIDE.try_with(|ride| ride.writes && ride.read.borrow().is_none())
        .unwrap_or(false)
}

/// The snapshot a door read of the running ride binds as `held`; `None`
/// outside a ride or before the facts copy's first read.
#[must_use]
pub fn door() -> Option<Arc<Snapshot>> {
    RIDE.try_with(|ride| ride.door.as_ref().and_then(|door| door.snapshot.clone()))
        .ok()
        .flatten()
}

/// Notes that the running ride decided on the grants copy at `grants` and
/// the facts copy at `facts`; the oldest of each stands.
pub(crate) fn held(grants: Arc<HeldGrants>, facts: &HeldSnapshot) {
    // NOTE: tokio LocalKey::try_with, outside a ride every copy is confirmed by its read.
    let _outside = RIDE.try_with(|ride| {
        let mut held = ride.held.borrow_mut();
        if held
            .grants
            .as_ref()
            .is_none_or(|older| older.generation > grants.generation)
        {
            held.grants = Some(grants);
        }
        if held
            .facts
            .as_ref()
            .is_none_or(|older| older.generation > facts.generation)
        {
            held.facts = Some(facts.clone());
        }
    });
}

/// Notes that the running ride decided on the binding lookup `taken`, which
/// the lookup copy holds at its snapshot, no older than the one the ride
/// began at.
pub(crate) fn held_binding(taken: Taken) {
    // NOTE: tokio LocalKey::try_with, outside a ride every copy is confirmed by its read.
    let _outside = RIDE.try_with(move |ride| {
        let mut held = ride.held.borrow_mut();
        if held.taken.is_none() {
            held.taken = Some(taken);
        } else {
            held.more_taken.push(taken);
        }
    });
}

/// Notes the transaction of the newest grant stamp a statement of the running
/// ride read through its door, whether it found a caller facts stamp the ride's
/// door snapshot did not see, and the transaction of the newest binding
/// stamp; the newest read stands, and one that found a stamp unseen.
pub(crate) fn observe_door(grants: i64, facts_behind: bool, newest_stamp: i64) {
    // NOTE: tokio LocalKey::try_with, outside a ride no statement reads them.
    let _outside = RIDE.try_with(|ride| {
        let bindings = stamps_read(ride.bindings.as_deref(), newest_stamp);
        let store = Revisions {
            grants,
            facts: door_read(ride.door.as_ref(), facts_behind),
            bindings,
            fence: None,
        };
        let mut observed = ride.observed.borrow_mut();
        let next = match observed.take() {
            Some(seen) => Revisions {
                grants: seen.grants.max(store.grants),
                facts: newer(seen.facts, store.facts),
                bindings: newer_bindings(seen.bindings, store.bindings),
                fence: None,
            },
            None => store,
        };
        *observed = Some(next);
    });
}

/// Names the operation the running ride serves.
pub fn serving(op: &'static str) {
    // NOTE: tokio LocalKey::try_with, outside a ride nothing is named.
    let _outside = RIDE.try_with(|ride| ride.op.set(Some(op)));
}

/// Counts `count` now, or, inside a ride, once its run is answered.
pub fn defer(count: impl FnOnce() + Send + 'static) {
    let mut count = Some(count);
    // NOTE: tokio LocalKey::try_with, outside a ride every count is made at once.
    let _outside = RIDE.try_with(|ride| {
        if let Some(count) = count.take() {
            ride.deferred.borrow_mut().push(Box::new(count));
        }
    });
    if let Some(count) = count {
        count();
    }
}

/// Runs `fut` as one request: the first read of the store's revisions inside
/// it serves every later one, and takes the fence revision when the request
/// `writes`.
pub fn scope<F: Future>(writes: bool, fut: F) -> impl Future<Output = F::Output> {
    READ.scope(
        OnceCell::new(),
        DECIDED.scope(std::sync::Mutex::default(), WRITES.scope(writes, fut)),
    )
}

/// Whether the running request may write, so its read of the store's
/// revisions takes their snapshot: inside a request that may write, and
/// outside every request.
#[must_use]
pub fn writing() -> bool {
    WRITES.try_with(|writes| *writes).unwrap_or(true)
}

/// What the running request's decisions rest on: the snapshot of the first
/// read its copies were confirmed at, and every party it read a copy by.
#[derive(Debug, Default)]
struct Decided {
    fence: Option<Arc<Snapshot>>,
    parties: std::collections::BTreeSet<uuid::Uuid>,
}

/// Notes that the running request confirmed a copy by a read under the
/// snapshot `fence`; the first stands, as every later copy holds what it saw.
pub(crate) fn confirmed(fence: &Arc<Snapshot>) {
    // NOTE: tokio LocalKey::try_with, outside a request no write re-checks a decision.
    let _outside = DECIDED.try_with(|decided| {
        decided
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .fence
            .get_or_insert_with(|| Arc::clone(fence));
    });
}

/// Notes that the running request read a party copy by `party`, so its
/// writes check that party's fence; a request that may not write, and a
/// ride that never commits, note nothing.
pub(crate) fn consulted(party: uuid::Uuid) {
    if !writing() || RIDE.try_with(|ride| !ride.writes).unwrap_or(false) {
        return;
    }
    // NOTE: tokio LocalKey::try_with, outside a request no write re-checks a decision.
    let _outside = DECIDED.try_with(|decided| {
        decided
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .parties
            .insert(party);
    });
}

/// Notes [`consulted`] for each of `parties`.
pub(crate) fn consulted_all(parties: impl IntoIterator<Item = uuid::Uuid>) {
    for party in parties {
        consulted(party);
    }
}

/// What the running request's decisions rest on (#6851), as `on` reads it.
///
/// A request that confirmed its copies decided on the snapshot of the first
/// read of the party store they were confirmed at, and the parties it read
/// them by, which `on` is given. One that read a copy and confirmed none is
/// unconfirmed, and its writes are refused; one that read none, and every
/// caller outside a request, decided on no party copy.
#[must_use]
pub fn decision<T>(
    on: impl FnOnce(&Arc<Snapshot>, &std::collections::BTreeSet<uuid::Uuid>) -> T,
) -> Decision<T> {
    DECIDED
        .try_with(|decided| {
            let decided = decided
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &decided.fence {
                Some(fence) => Decision::On(on(fence, &decided.parties)),
                None if decided.parties.is_empty() => Decision::Unchecked,
                None => Decision::Unconfirmed,
            }
        })
        .unwrap_or(Decision::Unchecked)
}

/// What a request's decisions rest on ([`decision`]).
#[derive(Debug, Clone)]
pub enum Decision<T> {
    /// It decided on no party copy.
    Unchecked,
    /// It read a party copy that no read of the store confirmed.
    Unconfirmed,
    /// It decided on copies confirmed at a snapshot of the store, as the
    /// reader of [`decision`] took them.
    On(T),
}

/// The revisions in force in the party store, the caller facts judged
/// against `held`, the snapshot the facts copy holds, and the binding stamps
/// against `bindings`, the snapshot the lookup copy holds: the ones the running
/// request read, or one indexed read on a connection of `pool` that is given
/// back before this returns.
///
/// # Errors
/// [`StorageError`] when the party store does not answer; a failed read is
/// not kept, and the next caller reads again.
pub(crate) async fn revisions(
    pool: &PgPool,
    held: Option<&HeldSnapshot>,
    bindings: Option<&HeldBindings>,
) -> Result<Revisions, StorageError> {
    let read = || async {
        let mut conn = acquire(pool).await?;
        store::read::revisions(&mut conn, held, bindings, writing()).await
    };
    // NOTE: tokio LocalKey::try_with, outside a request (a background task, a
    // test of a service) there is nothing to share the read with.
    let Ok(read_before) = READ.try_with(|read| read.get().cloned()) else {
        return read().await;
    };
    if let Some(read_before) = read_before {
        noted_read(&read_before);
        return Ok(read_before);
    }
    let fresh = read().await?;
    noted_read(&fresh);
    if let Some(fence) = &fresh.fence {
        confirmed(fence);
    }
    // NOTE: tokio OnceCell::set, a read a sibling future of the request
    // finished first stands, and both are revisions the store held.
    Ok(READ
        .try_with(|read| {
            match read.set(fresh.clone()) {
                Ok(()) | Err(_) => {}
            }
            read.get().cloned().unwrap_or_else(|| fresh.clone())
        })
        .unwrap_or(fresh))
}

/// Notes that the running ride read the store's revisions as `store`, which
/// its copies are then judged against when no statement read them.
fn noted_read(store: &Revisions) {
    // NOTE: tokio LocalKey::try_with, outside a ride the read confirms the copies at once.
    let _outside = RIDE.try_with(|ride| {
        let mut read = ride.read.borrow_mut();
        if read.is_none() {
            *read = Some(store.clone());
        }
    });
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
