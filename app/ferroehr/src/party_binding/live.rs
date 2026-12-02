// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! [`LiveBindings`]: this replica's copy of what resolves a login to a
//! `PERSON`.
//!
//! It holds the lookups of the binding side table and the names of the bound
//! `PERSON`s, so a request whose caller is held reads neither (#5771). Each
//! change of the side table stamps the parties, the keys and the group issuers
//! of the rows it wrote with its transaction id (`binding_stamp`,
//! `migrations/party/0012_binding_stamps.sql`, #6875). The copy holds the
//! snapshot it was confirmed at, and every lookup it holds reflects each
//! change that snapshot saw. The request's read of the store's revisions proves
//! it current by a newest stamp below that snapshot's xmin, or reads the
//! changes the snapshot did not see; the copy drops the lookups they reach and
//! moves to the snapshot of that read (`BindingCopy::confirm`), so a lookup is
//! taken only when no change to it is unseen at the request's read (#5891). The notification each change sends
//! on [`CHANNEL`] at commit drops the lookups it reaches before that read,
//! and a write of a `PERSON`'s version drops its name. A listener that
//! connects or loses its connection drops everything, and while it is down
//! every request reads the store. A request whose own commit changed the side
//! table drops every name before it answers ([`tracking`]). A lookup is held
//! for the date it was read on, since the professional and representation
//! states it carries are judged on that date. A read that a drop overtook
//! keeps nothing. No openEHR spec governs resolving
//! a login to a party: our own design.

use crate::db::domain::Domain;
use futures::FutureExt as _;
use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use ferrohealth_smart::party::source::{Lookup, PartyRecord};
use ferrohealth_smart::party::{Membership, PartyRef, Represented};
use moka::future::Cache;
use opentelemetry::KeyValue;
use uuid::Uuid;

use crate::db::snapshot::Snapshot;
use crate::memory::{self, Held, Weigh};
use crate::party_binding::grants::live::revisions::BindingsRead;
use crate::policy_register::listen::{Dropping, Listened, Subscriber};

/// The channel a change of the binding side table or of a `PERSON`'s version
/// notifies, and every replica listens on.
pub const CHANNEL: &str = "ferroehr_party_binding";

/// How many logins' lookups, and how many names, a replica holds.
pub const CAPACITY: u64 = 65_536;

/// How many stripes the lookups' store reads are spread over.
const STRIPES: usize = 64;

/// The `copy` label of the lookups.
const LOOKUPS: &str = "binding";
/// The `copy` label of the names.
const NAMES: &str = "party_name";
/// The drop `scope` of a lookup a change set reached.
const REACHED: &str = "binding_changed";

tokio::task_local! {
    /// Set when a commit of the running request changed the side table.
    static CHANGED: AtomicBool;
}

/// Records that the running request's commit changed the binding side table,
/// so the request drops this replica's copy before it answers, and answers
/// once the access fences of the change hold (#6851).
pub(crate) fn note_change() {
    crate::party_binding::fence::changed();
    // NOTE: tokio LocalKey::try_with, outside a tracked request (a refill, a
    // test) there is no request to answer, and the notification covers it.
    match CHANGED.try_with(|changed| changed.store(true, Ordering::Release)) {
        Ok(()) | Err(_) => {}
    }
}

/// Runs `fut`, returning its output and whether a commit inside it changed
/// the binding side table.
pub fn tracking<F: Future>(fut: F) -> impl Future<Output = (F::Output, bool)> {
    CHANGED.scope(
        AtomicBool::new(false),
        fut.map(|output| {
            let changed = CHANGED.with(|changed| changed.load(Ordering::Acquire));
            (output, changed)
        }),
    )
}

/// What a lookup is held under: the login's key, the group issuer its
/// memberships are read under, and the date its states are judged on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LookupKey {
    pub(crate) issuer: String,
    pub(crate) identifier_type: String,
    pub(crate) value: String,
    pub(crate) group_issuer: Option<String>,
    pub(crate) today: String,
}

impl Weigh for LookupKey {
    fn heap(&self) -> usize {
        self.issuer
            .heap()
            .saturating_add(self.identifier_type.heap())
            .saturating_add(self.value.heap())
            .saturating_add(self.group_issuer.heap())
            .saturating_add(self.today.heap())
    }
}

impl Weigh for Lookup {
    fn heap(&self) -> usize {
        match self {
            Self::Parties(records) => records.iter().fold(
                records.capacity() * size_of::<PartyRecord>(),
                |total, record| total.saturating_add(record_heap(record)),
            ),
            // NOTE: our own design, a tombstone and any later outcome own nothing beside the enum.
            _ => 0,
        }
    }
}

/// The bytes a party record owns on the heap, read through its accessors,
/// so each text counts its length.
fn record_heap(record: &PartyRecord) -> usize {
    let memberships = record
        .memberships()
        .iter()
        .map(|membership: &Membership| {
            size_of::<Membership>()
                .saturating_add(reference_heap(membership.group()))
                .saturating_add(membership.identifier().len())
        })
        .fold(0_usize, usize::saturating_add);
    let represents = record
        .represents()
        .iter()
        .map(|represented: &Represented| {
            size_of::<Represented>()
                .saturating_add(reference_heap(represented.subject()))
                .saturating_add(represented.relationship().map_or(0, str::len))
        })
        .fold(0_usize, usize::saturating_add);
    reference_heap(record.party())
        .saturating_add(memberships)
        .saturating_add(represents)
}

/// The bytes a party reference owns on the heap: its three texts.
fn reference_heap(reference: &PartyRef) -> usize {
    reference
        .namespace()
        .len()
        .saturating_add(reference.type_name().len())
        .saturating_add(reference.id().len())
}

/// A lookup as the store answered it: the lookup and the parties of the rows
/// it read.
#[derive(Debug)]
pub(crate) struct Filled {
    /// The lookup.
    pub(crate) lookup: Lookup,
    /// Every key row's party, membership group and represented subject the
    /// read met, so a change of any of their rows drops the lookup.
    pub(crate) parties: Vec<Uuid>,
}

/// A lookup a ride took: its key and what the copy held for it, which the
/// changes an exact read of the stamps finds are judged against.
#[derive(Debug, Clone)]
pub(crate) struct Taken {
    key: LookupKey,
    kept: Arc<Kept>,
}

impl Taken {
    /// Whether any of `changes` can alter what the lookup answered.
    pub(crate) fn reached_by(&self, changes: &[Change]) -> bool {
        changes
            .iter()
            .any(|change| change.reaches(&self.key, &self.kept))
    }
}

/// A held lookup with the parties it rests on, sorted.
#[derive(Debug)]
struct Kept {
    lookup: Lookup,
    parties: Box<[Uuid]>,
}

impl Weigh for Kept {
    fn heap(&self) -> usize {
        self.lookup
            .heap()
            .saturating_add(self.parties.len().saturating_mul(size_of::<Uuid>()))
    }
}

/// The change set a transaction that changed the side table notifies.
#[derive(Debug, serde::Deserialize)]
struct Changed {
    /// What it changed.
    c: Vec<Change>,
}

/// One change of a change set, as a stamp or a notification names it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(untagged)]
pub enum Change {
    /// The rows of a party changed.
    Party {
        /// The party.
        p: Uuid,
    },
    /// The key rows of a login key changed: its issuer, type and value.
    Key {
        /// The issuer, the type and the value.
        k: (String, String, String),
    },
    /// A group identifier under an issuer changed.
    Groups {
        /// The issuer.
        g: String,
    },
    /// A change no row names, `"*"`, or one this copy does not read.
    Every(String),
}

impl Change {
    /// Whether the change can alter what `kept`, held under `key`, answers.
    fn reaches(&self, key: &LookupKey, kept: &Kept) -> bool {
        match self {
            Self::Party { p } => kept.parties.binary_search(p).is_ok(),
            Self::Key {
                k: (issuer, identifier_type, value),
            } => {
                key.issuer == *issuer
                    && key.identifier_type == *identifier_type
                    && key.value == *value
            }
            Self::Groups { g } => key.group_issuer.as_deref() == Some(g.as_str()),
            Self::Every(_) => true,
        }
    }

    /// The changes the store's text `changes` names; one that does not read
    /// is a change no row names, which drops every lookup.
    pub(crate) fn read_all(changes: &str) -> Arc<[Change]> {
        serde_json::from_str::<Vec<Change>>(changes).map_or_else(
            |_unread| Arc::from([Change::Every(String::new())]),
            Arc::from,
        )
    }
}

/// The snapshot the lookup copy was confirmed at, numbered by its moves: each
/// lookup it holds reflects every change that snapshot saw.
#[derive(Debug, Clone, Default)]
pub struct HeldBindings {
    /// How many times the copy moved its snapshot.
    pub(crate) generation: u64,
    /// `None` before the copy's first confirmation.
    pub(crate) snapshot: Option<Arc<Snapshot>>,
}

/// The lookups and names this replica holds.
#[derive(Debug)]
struct BindingCopy {
    lookups: Cache<LookupKey, Arc<Kept>>,
    names: Cache<Uuid, Option<String>>,
    /// The snapshot every held lookup reflects.
    held: RwLock<Arc<HeldBindings>>,
    /// Moved by every drop, so a read that started before one keeps nothing.
    drops: AtomicU64,
    /// A lookup's store read runs under the stripe its key hashes to.
    reading: Box<[tokio::sync::Mutex<()>]>,
}

impl BindingCopy {
    fn new(capacity: u64) -> Self {
        Self::striped(capacity, STRIPES)
    }

    fn striped(capacity: u64, stripes: usize) -> Self {
        Self {
            lookups: Cache::builder().max_capacity(capacity).build(),
            names: Cache::builder().max_capacity(capacity).build(),
            held: RwLock::default(),
            drops: AtomicU64::new(0),
            reading: (0..stripes.max(1))
                .map(|_| tokio::sync::Mutex::new(()))
                .collect(),
        }
    }

    /// The stripe `key`'s store read runs under.
    #[expect(
        clippy::indexing_slicing,
        reason = "the index is reduced modulo the stripe count, at least 1, so it lies in bounds"
    )]
    fn stripe(&self, key: &LookupKey) -> &tokio::sync::Mutex<()> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let [low, ..] = hasher.finish().to_le_bytes();
        &self.reading[usize::from(low) % self.reading.len()]
    }

    fn held(&self) -> Arc<HeldBindings> {
        Arc::clone(&self.held.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Drops every lookup `changes` reaches, or every lookup when one of them
    /// is a change no row names.
    async fn drop_reached(&self, changes: &[Change]) {
        let every = changes.iter().find_map(|change| match change {
            Change::Every(text) => Some(text.as_str()),
            Change::Party { .. } | Change::Key { .. } | Change::Groups { .. } => None,
        });
        if let Some(change) = every {
            tracing::debug!(change, "a binding change no row names drops every lookup");
        }
        self.drops.fetch_add(1, Ordering::AcqRel);
        if every.is_some() {
            dropped(LOOKUPS);
            self.lookups.invalidate_all();
            return;
        }
        let reached: Vec<Arc<LookupKey>> = self
            .lookups
            .iter()
            .filter(|(key, kept)| changes.iter().any(|change| change.reaches(key, kept)))
            .map(|(key, _)| key)
            .collect();
        for key in reached {
            dropped(REACHED);
            self.lookups.invalidate(key.as_ref()).await;
        }
    }

    /// Applies the changes a read under `snapshot` found unseen by the
    /// snapshot of `generation`: drops every lookup they reach, then moves to
    /// `snapshot` unless another read moved the copy first. A copy another read
    /// already moved to a snapshot that sees every transaction `snapshot` sees
    /// applied these changes or more, and drops nothing. A lookup read
    /// before the drops is dropped by them or kept by none (`drops`), so each
    /// held lookup reflects every change the snapshot held saw.
    async fn confirm(&self, changes: &[Change], snapshot: Option<&Arc<Snapshot>>, generation: u64) {
        let held = self.held();
        if let (Some(read), Some(moved)) = (snapshot, held.snapshot.as_deref())
            && held.generation != generation
            && moved.covers(read)
        {
            return;
        }
        self.drop_reached(changes).await;
        let Some(snapshot) = snapshot else {
            return;
        };
        let mut held = self.held.write().unwrap_or_else(PoisonError::into_inner);
        if held.generation == generation {
            *held = Arc::new(HeldBindings {
                generation: generation.saturating_add(1),
                snapshot: Some(Arc::clone(snapshot)),
            });
        }
    }

    /// Moves to `snapshot`, under which a read found no stamp unseen by the
    /// snapshot of `generation`, unless another read moved the copy first. No
    /// change lies between the two, so every held lookup, and every read in
    /// flight since the copy held the older one, reflects what `snapshot` saw.
    fn advance(&self, snapshot: &Arc<Snapshot>, generation: u64) {
        let mut held = self.held.write().unwrap_or_else(PoisonError::into_inner);
        if held.generation == generation {
            *held = Arc::new(HeldBindings {
                generation: generation.saturating_add(1),
                snapshot: Some(Arc::clone(snapshot)),
            });
        }
    }

    /// Drop the name of `party`.
    async fn forget_name(&self, party: Uuid) {
        self.drops.fetch_add(1, Ordering::AcqRel);
        dropped(NAMES);
        self.names.invalidate(&party).await;
    }

    /// Drop every name.
    fn forget_names(&self) {
        self.drops.fetch_add(1, Ordering::AcqRel);
        dropped(NAMES);
        self.names.invalidate_all();
    }

    /// Drop every lookup and every name.
    fn forget_all(&self) {
        self.drops.fetch_add(1, Ordering::AcqRel);
        dropped("every");
        self.lookups.invalidate_all();
        self.names.invalidate_all();
    }
}

impl Subscriber for BindingCopy {
    fn notified<'a>(&'a self, payload: &'a str) -> Dropping<'a> {
        Box::pin(async move {
            // NOTE: our own design (#6403), the side table's commit notifies its change set and
            // a PERSON's version its container; any other payload drops all.
            if let Ok(party) = payload.parse::<Uuid>() {
                self.forget_name(party).await;
            } else {
                match serde_json::from_str::<Changed>(payload) {
                    Ok(changed) => self.drop_reached(&changed.c).await,
                    Err(_) => self.forget_all(),
                }
            }
        })
    }

    fn reset(&self) -> Dropping<'_> {
        self.forget_all();
        Box::pin(std::future::ready(()))
    }
}

/// This replica's copy of the binding lookups and the bound `PERSON`s'
/// names, with the listener that keeps it fresh.
#[derive(Debug)]
pub struct LiveBindings {
    copy: Arc<BindingCopy>,
    listened: Arc<Listened>,
}

impl Default for LiveBindings {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveBindings {
    /// An empty copy whose listener is not yet connected, so every request
    /// reads the store until [`crate::policy_register::listen::Listeners::spawn`] connects it.
    #[must_use]
    pub fn new() -> Self {
        let copy = Arc::new(BindingCopy::new(CAPACITY));
        let dropping: Arc<dyn Subscriber> = Arc::<BindingCopy>::clone(&copy);
        Self {
            copy,
            listened: Arc::new(Listened::with_subscriber(CHANNEL, Domain::Party, dropping)),
        }
    }

    /// The listener on [`CHANNEL`].
    #[must_use]
    pub fn listened(&self) -> &Arc<Listened> {
        &self.listened
    }

    /// What the copy holds: the lookups, and the names, with their bytes.
    #[must_use]
    pub fn held(&self) -> (Held, Held) {
        (
            memory::held(&self.copy.lookups),
            memory::held(&self.copy.names),
        )
    }

    /// Runs the copy's pending cache upkeep ([`crate::service::upkeep`]).
    pub(crate) async fn upkeep(&self) {
        self.copy.lookups.run_pending_tasks().await;
        self.copy.names.run_pending_tasks().await;
    }

    /// Drop every lookup and name this replica holds.
    pub fn forget_all(&self) {
        self.copy.forget_all();
    }

    /// The snapshot the lookups are confirmed at, which a read of the
    /// store's revisions judges the binding stamps against.
    #[must_use]
    pub fn confirmed_at(&self) -> Arc<HeldBindings> {
        self.copy.held()
    }

    /// Applies an exact read of the stamps made under `snapshot` against the
    /// copy at `generation`: moves to `snapshot` when it found none unseen,
    /// and otherwise drops the lookups the changes reach before it moves.
    pub(crate) async fn settle(
        &self,
        read: &BindingsRead,
        snapshot: Option<&Arc<Snapshot>>,
        generation: u64,
    ) {
        match read {
            BindingsRead::Seen => {
                if let Some(snapshot) = snapshot {
                    self.copy.advance(snapshot, generation);
                }
            }
            BindingsRead::Behind {
                changes: Some(changes),
                snapshot,
                generation,
            } => {
                self.copy
                    .confirm(changes, snapshot.as_ref(), *generation)
                    .await;
            }
            BindingsRead::Settled {
                snapshot,
                generation,
            } => self.copy.advance(snapshot, *generation),
            BindingsRead::Behind { changes: None, .. } | BindingsRead::Unread { .. } => {}
        }
    }

    /// Confirms a copy that held no snapshot at `snapshot`, which the store
    /// took before this call: every lookup is dropped first, and a read in
    /// flight is kept by none, so what it holds after reflects `snapshot`.
    pub(crate) async fn confirm_empty(&self, snapshot: Arc<Snapshot>, generation: u64) {
        self.copy
            .confirm(&[Change::Every(String::new())], Some(&snapshot), generation)
            .await;
    }

    /// Drop every name this replica holds.
    pub fn forget_names(&self) {
        self.copy.forget_names();
    }

    /// Whether the listener is down, so a lookup reads the store and holds
    /// nothing; such a read is counted.
    pub(crate) fn unlistened(&self) -> bool {
        self.listened.unlistened()
    }

    /// The lookup held for `key` when no change to it is unseen at the
    /// store's revisions the request read (`store`): the copy first applies
    /// the stamps the read found unseen ([`BindingCopy::confirm`]); else
    /// `read` it and hold it unless a drop overtook the read (#5891, #6875).
    /// A read that judged no stamp reads the store and holds nothing. With
    /// no `store`, a ride's, any held lookup is taken and the ride is judged
    /// against the snapshot it began at (#6320). Concurrent misses of one key
    /// wait for one read under the key's stripe, and each reads on its own
    /// only when that read failed (#6374).
    ///
    /// # Errors
    /// The error of `read`, which is never held.
    pub(crate) async fn lookup<E>(
        &self,
        key: LookupKey,
        store: Option<&BindingsRead>,
        read: impl Future<Output = Result<Filled, E>>,
    ) -> Result<Lookup, E> {
        match store {
            Some(BindingsRead::Unread { newest_stamp })
                if !crate::party_binding::grants::live::revisions::stamps_read(
                    Some(&self.copy.held()),
                    *newest_stamp,
                )
                .proves_current() =>
            {
                looked_up(LOOKUPS, "unconfirmed");
                let read = read.await;
                refilled(LOOKUPS, read.is_ok());
                let filled = read?;
                crate::party_binding::request::consulted_all(filled.parties.iter().copied());
                return Ok(filled.lookup);
            }
            Some(BindingsRead::Behind {
                changes,
                snapshot,
                generation,
            }) => {
                let every = [Change::Every(String::new())];
                let changes = changes.as_deref().unwrap_or(&every);
                self.copy
                    .confirm(changes, snapshot.as_ref(), *generation)
                    .await;
            }
            Some(BindingsRead::Settled {
                snapshot,
                generation,
            }) => self.copy.advance(snapshot, *generation),
            Some(BindingsRead::Seen | BindingsRead::Unread { .. }) | None => {}
        }
        if let Some(kept) = self.copy.lookups.get(&key).await {
            crate::party_binding::request::consulted_all(kept.parties.iter().copied());
            looked_up(LOOKUPS, "hit");
            let lookup = kept.lookup.clone();
            crate::party_binding::request::held_binding(Taken { key, kept });
            return Ok(lookup);
        }
        looked_up(LOOKUPS, "miss");
        self.read_through(key, read).await
    }

    /// [`Self::lookup`] past a miss: under `key`'s stripe, the lookup a miss
    /// it waited for just held, or `read` it and hold it unless a drop
    /// overtook the read.
    async fn read_through<E>(
        &self,
        key: LookupKey,
        read: impl Future<Output = Result<Filled, E>>,
    ) -> Result<Lookup, E> {
        let stripe = self.copy.stripe(&key);
        let _reading = if let Ok(reading) = stripe.try_lock() {
            reading
        } else {
            let reading = stripe.lock().await;
            if let Some(kept) = self.copy.lookups.get(&key).await {
                crate::party_binding::request::consulted_all(kept.parties.iter().copied());
                let lookup = kept.lookup.clone();
                crate::party_binding::request::held_binding(Taken { key, kept });
                return Ok(lookup);
            }
            reading
        };
        let seen = self.copy.drops.load(Ordering::Acquire);
        let read = read.await;
        refilled(LOOKUPS, read.is_ok());
        let Filled {
            lookup,
            mut parties,
        } = read?;
        parties.sort_unstable();
        parties.dedup();
        crate::party_binding::request::consulted_all(parties.iter().copied());
        let kept = Arc::new(Kept {
            lookup: lookup.clone(),
            parties: parties.into_boxed_slice(),
        });
        self.copy
            .lookups
            .insert(key.clone(), Arc::clone(&kept))
            .await;
        if self.copy.drops.load(Ordering::Acquire) != seen {
            self.copy.lookups.invalidate(&key).await;
        }
        crate::party_binding::request::held_binding(Taken { key, kept });
        Ok(lookup)
    }

    /// The name held for the `PERSON` `party`, or `read` it and hold it
    /// unless a drop overtook the read; with the listener down, `read` it and
    /// hold nothing.
    ///
    /// # Errors
    /// The error of `read`, which is never held.
    pub(crate) async fn name<E>(
        &self,
        party: Uuid,
        read: impl Future<Output = Result<Option<String>, E>>,
    ) -> Result<Option<String>, E> {
        if self.listened.unlistened() {
            return read.await;
        }
        if let Some(held) = self.copy.names.get(&party).await {
            looked_up(NAMES, "hit");
            return Ok(held);
        }
        looked_up(NAMES, "miss");
        let seen = self.copy.drops.load(Ordering::Acquire);
        let read = read.await;
        refilled(NAMES, read.is_ok());
        let name = read?;
        self.copy.names.insert(party, name.clone()).await;
        if self.copy.drops.load(Ordering::Acquire) != seen {
            self.copy.names.invalidate(&party).await;
        }
        Ok(name)
    }
}

/// Count one lookup in `copy` as `result`.
fn looked_up(copy: &'static str, result: &'static str) {
    crate::party_binding::request::defer(move || {
        crate::telemetry::access_path::metrics().copy_lookups.add(
            1,
            &[KeyValue::new("copy", copy), KeyValue::new("result", result)],
        );
    });
}

/// Count one read that refills `copy`, by whether it succeeded.
fn refilled(copy: &'static str, ok: bool) {
    crate::party_binding::request::defer(move || {
        crate::telemetry::access_path::metrics().copy_refills.add(
            1,
            &[
                KeyValue::new("copy", copy),
                KeyValue::new("outcome", if ok { "ok" } else { "failed" }),
            ],
        );
    });
}

/// Count one drop of `scope`.
fn dropped(scope: &'static str) {
    crate::telemetry::access_path::metrics()
        .copy_drops
        .add(1, &[KeyValue::new("scope", scope)]);
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
