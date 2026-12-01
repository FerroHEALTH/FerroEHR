// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party store's revisions as one request reads them (#6048).
//!
//! Every fact of the party store a decision rests on is held in a copy this
//! replica keeps by notification: the binding lookups, the grants and the
//! caller facts. A notification arrives after the commit it reports, so each
//! copy is taken only once the request has read the store's revisions and
//! found the copy at them. A request reads them once, in one indexed read on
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
//! have counted waits in [`defer`] and goes with it. No openEHR spec governs
//! the copies: our own design.

use std::cell::{Cell, RefCell};
use std::future::Future;

use sqlx::PgPool;
use tokio::sync::OnceCell;

use std::sync::Arc;

use crate::db::acquire::acquire;
use crate::db::snapshot::Snapshot;
use crate::party_binding::grants::live::revisions::{
    BindingsRead, FactsRead, HeldSnapshot, Revisions,
};
use crate::party_binding::grants::store;
use crate::party_binding::live::HeldBindings;
use crate::storage::error::StorageError;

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
    op: Cell<Option<&'static str>>,
    deferred: RefCell<Vec<Deferred>>,
}

/// The least revisions the copies a ride decided on held; `None` where it
/// took no copy.
#[derive(Debug, Clone, Default)]
struct Held {
    grants: Option<i64>,
    facts: Option<HeldSnapshot>,
    /// Whether it took a binding lookup.
    bindings: bool,
}

/// The least of `held` and `at`.
fn least(held: Option<i64>, at: i64) -> i64 {
    held.map_or(at, |held| held.min(at))
}

impl Held {
    /// Whether the copies held every change up to `store`.
    fn covers(&self, store: &Revisions) -> bool {
        self.grants.is_none_or(|held| held >= store.grants)
            && self
                .facts
                .as_ref()
                .is_none_or(|held| held.holds(&store.facts))
            && (!self.bindings || store.bindings == BindingsRead::Seen)
    }

    /// Whether the run took any copy.
    fn any(&self) -> bool {
        self.grants.is_some() || self.facts.is_some() || self.bindings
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
        (BindingsRead::Seen, BindingsRead::Seen) => BindingsRead::Seen,
        (BindingsRead::Seen, other) | (other, _) => other,
    }
}

/// What a ride's run comes to.
#[must_use = "a run the store overtook must not be answered"]
pub struct Ridden {
    held: Held,
    /// The snapshot the lookup copy was confirmed at when the ride began.
    bindings: Option<Arc<HeldBindings>>,
    reference: Option<Revisions>,
    op: Option<&'static str>,
    deferred: Vec<Deferred>,
}

impl std::fmt::Debug for Ridden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ridden")
            .field("held", &self.held)
            .field("bindings", &self.bindings)
            .field("reference", &self.reference)
            .field("op", &self.op)
            .field("deferred", &self.deferred.len())
            .finish()
    }
}

impl Ridden {
    /// Whether the run may be answered: the copies it decided on held the
    /// revisions its statements read, or, when none read them, the revisions
    /// one indexed read on a connection of `pool` finds now. An answered run
    /// counts what it held back.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer that read.
    pub async fn held(mut self, pool: &PgPool) -> Result<bool, StorageError> {
        if !self.held.any() {
            self.count();
            return Ok(true);
        }
        let store = if let Some(store) = self.reference.take() {
            store
        } else {
            let mut conn = acquire(pool).await?;
            store::read::revisions(
                &mut conn,
                self.held.facts.as_ref(),
                self.bindings.as_deref(),
                false,
            )
            .await?
        };
        let held = self.held.covers(&store);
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

/// Runs `fut` as a ride: the copies decide as they stand.
///
/// The store's revisions are taken from the statements that read them, the
/// caller facts judged against `door`, the snapshot the facts copy holds as
/// it begins, and the binding stamps against `bindings`, the snapshot the
/// lookup copy is confirmed at as it begins. Inside a [`scope`] only.
pub async fn ride<F: Future>(
    door: Option<HeldSnapshot>,
    bindings: Option<Arc<HeldBindings>>,
    fut: F,
) -> (F::Output, Ridden) {
    // NOTE: our own design (#6320), revisions the request read before its ride (the token's
    // standing) are what its copies are judged by, and no statement of the ride reads them again.
    let ride = Ride {
        read: RefCell::new(READ.try_with(|read| read.get().cloned()).ok().flatten()),
        door,
        bindings,
        ..Ride::default()
    };
    RIDE.scope(ride, async move {
        let output = fut.await;
        let ridden = RIDE.with(|ride| {
            let observed = ride.observed.take();
            Ridden {
                held: ride.held.take(),
                bindings: ride.bindings.clone(),
                reference: observed.or_else(|| ride.read.take()),
                op: ride.op.get(),
                deferred: ride.deferred.take(),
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

/// The snapshots a door read of the running ride binds as `held`: the facts
/// copy's and the lookup copy's, as the ride began (#6875).
///
/// It binds as one text, the two snapshots joined by `|` with an absent one
/// empty, which a statement casts with
/// `string_to_array($n::text, '|', '')::pg_snapshot[]`; NULL when neither is
/// held. A snapshot text never holds `|` (PostgreSQL 19, "Transaction ID and
/// Snapshot Information Functions": `xmin:xmax:xip_list`).
#[derive(Debug, Clone, Default)]
pub struct Door {
    facts: Option<Arc<Snapshot>>,
    bindings: Option<Arc<Snapshot>>,
}

impl Door {
    /// The text the door binds; `None` when neither snapshot is held.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        if self.facts.is_none() && self.bindings.is_none() {
            return None;
        }
        let facts = self.facts.as_deref().map_or("", Snapshot::text);
        let bindings = self.bindings.as_deref().map_or("", Snapshot::text);
        let mut text =
            String::with_capacity(facts.len().saturating_add(bindings.len()).saturating_add(1));
        text.push_str(facts);
        text.push('|');
        text.push_str(bindings);
        Some(text)
    }
}

/// Bound as its text ([`Door`]).
impl sqlx::Type<sqlx::Postgres> for Door {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <str as sqlx::Type<sqlx::Postgres>>::type_info()
    }

    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <str as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl sqlx::Encode<'_, sqlx::Postgres> for Door {
    /// Writes the two texts and the `|` between them into a buffer grown by
    /// exactly their length, with no allocation beside it (#6664).
    fn encode_by_ref(
        &self,
        buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        if self.facts.is_none() && self.bindings.is_none() {
            return Ok(sqlx::encode::IsNull::Yes);
        }
        let facts = self.facts.as_deref().map_or("", Snapshot::text).as_bytes();
        let bindings = self
            .bindings
            .as_deref()
            .map_or("", Snapshot::text)
            .as_bytes();
        let past_spare = buf
            .spare_capacity_mut()
            .len()
            .checked_add(facts.len())
            .and_then(|len| len.checked_add(bindings.len()))
            .and_then(|len| len.checked_add(1))
            .ok_or("the bind buffer would overflow")?;
        buf.reserve_exact(past_spare);
        buf.extend_from_slice(facts);
        buf.push(b'|');
        buf.extend_from_slice(bindings);
        Ok(sqlx::encode::IsNull::No)
    }

    fn size_hint(&self) -> usize {
        let len =
            |snapshot: &Option<Arc<Snapshot>>| snapshot.as_deref().map_or(0, |s| s.text().len());
        len(&self.facts)
            .saturating_add(len(&self.bindings))
            .saturating_add(1)
    }
}

/// The snapshots a door read of the running ride binds as `held`; neither
/// outside a ride, nor before each copy's first read.
#[must_use]
pub fn door() -> Door {
    RIDE.try_with(|ride| Door {
        facts: ride.door.as_ref().and_then(|door| door.snapshot.clone()),
        bindings: ride
            .bindings
            .as_ref()
            .and_then(|held| held.snapshot.clone()),
    })
    .unwrap_or_default()
}

/// Notes that the running ride decided on the grants copy at `grants` and
/// the facts copy at `facts`.
pub(crate) fn held(grants: i64, facts: &HeldSnapshot) {
    // NOTE: tokio LocalKey::try_with, outside a ride every copy is confirmed by its read.
    let _outside = RIDE.try_with(|ride| {
        let mut held = ride.held.borrow_mut();
        held.grants = Some(least(held.grants, grants));
        if held
            .facts
            .as_ref()
            .is_none_or(|older| older.generation > facts.generation)
        {
            held.facts = Some(facts.clone());
        }
    });
}

/// Notes that the running ride decided on a binding lookup, which the lookup
/// copy holds at its snapshot, no older than the one the ride began at.
pub(crate) fn held_binding() {
    // NOTE: tokio LocalKey::try_with, outside a ride every copy is confirmed by its read.
    let _outside = RIDE.try_with(|ride| ride.held.borrow_mut().bindings = true);
}

/// Notes the party store's grant revision a statement of the running ride
/// read through its door, and whether it found a caller facts stamp or a
/// binding stamp the ride's door snapshots did not see; the newest read
/// stands, and one that found a stamp unseen.
pub(crate) fn observe_door(grants: i64, facts_behind: bool, bindings_behind: bool) {
    // NOTE: tokio LocalKey::try_with, outside a ride no statement reads them.
    let _outside = RIDE.try_with(|ride| {
        let bindings = if bindings_behind {
            BindingsRead::Behind {
                changes: None,
                snapshot: None,
                generation: ride.bindings.as_ref().map_or(0, |held| held.generation),
            }
        } else {
            BindingsRead::Seen
        };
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
/// ride, which never writes, note nothing.
pub(crate) fn consulted(party: uuid::Uuid) {
    if !writing() || riding() {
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
