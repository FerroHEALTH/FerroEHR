// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party side of the access fences (#6851, #6854).
//!
//! A change of a binding row a copy is read by raises the fence of each party
//! the copies key it by in `access_fence_party`, under that party's row lock
//! alone (`party/0011`). The clinical database knows
//! each party only by its keyed digest ([`FenceKey`]), whose key this
//! database holds, so the clinical database alone cannot reverse a digest.
//! A request that changed binding rows is tracked ([`tracking`]), so it
//! answers only once its fences are raised. No openEHR spec governs the
//! copies or their fences: our own design.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::FutureExt as _;
use hmac::{Hmac, KeyInit as _, Mac as _};
use rand::RngCore as _;
use sha2::Sha256;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::storage::error::StorageError;

/// The digest every decision checks beside its own parties: a fence raised
/// for everyone, by a change no party names (a refill, an erasure, a
/// `TRUNCATE`, a key space change).
pub const SENTINEL: [u8; DIGEST] = [0; DIGEST];

/// The bytes of a digest: HMAC-SHA256 truncated to its leftmost half (RFC
/// 2104 §5).
pub const DIGEST: usize = 16;

/// The HMAC-SHA256 block size (RFC 2104 §2).
const BLOCK: usize = 64;

/// The key of the fence digests: HMAC-SHA256 (RFC 2104) over a party's 16
/// bytes, truncated to [`DIGEST`] bytes. Its `Debug` names no key material.
#[derive(Clone)]
pub struct FenceKey {
    mac: Hmac<Sha256>,
}

impl std::fmt::Debug for FenceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FenceKey(..)")
    }
}

impl FenceKey {
    /// The key over the 32 bytes `key`.
    #[must_use]
    pub fn new(key: &[u8; 32]) -> Self {
        // NOTE: RFC 2104 §2, a key shorter than the block is zero-padded to it, as this copy does.
        let mut block = hmac::digest::Key::<Hmac<Sha256>>::default();
        for (slot, byte) in block.iter_mut().zip(key.iter()) {
            *slot = *byte;
        }
        Self {
            mac: Hmac::<Sha256>::new(&block),
        }
    }

    /// The digest the clinical database knows `party` by.
    #[must_use]
    pub fn digest(&self, party: Uuid) -> [u8; DIGEST] {
        let mut mac = self.mac.clone();
        mac.update(party.as_bytes());
        let mut digest = [0; DIGEST];
        for (slot, byte) in digest.iter_mut().zip(mac.finalize().into_bytes()) {
            *slot = byte;
        }
        digest
    }
}

/// The key of the fence digests in force and the fence epoch it belongs to.
#[derive(Debug, Clone)]
pub struct FenceState {
    /// The key.
    pub key: FenceKey,
    /// The party store's fence epoch the key was read in (`party/0011`).
    pub epoch: i64,
}

/// Draws the first key of the fence digests when the store holds none, on
/// the schema-preparation connection `conn`.
///
/// It comes from the operating system's random source (`rand::rngs::OsRng`,
/// <https://docs.rs/rand/0.8/rand/rngs/struct.OsRng.html>).
///
/// # Errors
/// [`StorageError`] when the store does not answer, or when the operating
/// system's random source fails.
pub async fn draw_key(conn: &mut PgConnection) -> Result<(), StorageError> {
    let mut key = [0_u8; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut key)
        .map_err(StorageError::FenceRandom)?;
    let pad = |byte: u8| -> Vec<u8> {
        (0..BLOCK)
            .map(|i| key.get(i).copied().unwrap_or(0) ^ byte)
            .collect()
    };
    sqlx::query(
        "INSERT INTO party.access_fence_key (generation, key, inner_pad, outer_pad) \
         SELECT 1, $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM party.access_fence_key)",
    )
    .bind(key.as_slice())
    .bind(pad(0x36))
    .bind(pad(0x5c))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The key of the fence digests in force and the epoch in force, on the
/// party connection `conn`, in one read.
///
/// # Errors
/// [`StorageError::FenceKey`] when the store holds no key (the schema
/// preparation draws it) or a malformed one, and [`StorageError::Database`]
/// when the store does not answer.
pub async fn state(conn: &mut PgConnection) -> Result<FenceState, StorageError> {
    let (key, epoch): (Option<Vec<u8>>, i64) = sqlx::query_as(
        "SELECT (SELECT k.key FROM access_fence_key k \
                  ORDER BY k.generation = m.key_generation DESC, k.generation DESC LIMIT 1), \
                m.epoch FROM access_fence_mode m",
    )
    .fetch_one(&mut *conn)
    .await?;
    let key = key.ok_or(StorageError::FenceKey("is missing: prepare the schema"))?;
    let key = <[u8; 32]>::try_from(key.as_slice())
        .map(|key| FenceKey::new(&key))
        .map_err(|_short| StorageError::FenceKey("is not 32 bytes"))?;
    Ok(FenceState { key, epoch })
}

/// The clinical database the clinical pool serves, as the boot reads it: its
/// system identifier, its name, and the order of its sentinel's epoch, the
/// floor of the next move.
#[derive(Debug, sqlx::FromRow)]
pub struct Clinical {
    /// Its cluster's system identifier.
    pub system: String,
    /// Its name.
    pub database: String,
    /// The order of its sentinel's epoch, 0 before the first copy.
    pub floor: i64,
}

/// Sets the door mode from the database `clinical` the clinical pool serves.
///
/// It refreshes the epoch above the clinical floor first, then sets whether
/// this party database raises its fences through the clinical door, on
/// `conn`; whether it does.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, and when the move cannot
/// take its lock within its `lock_timeout`.
pub async fn set_mode(conn: &mut PgConnection, clinical: &Clinical) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT party.access_fence_set_mode($1, $2, $3)")
            .bind(&clinical.system)
            .bind(&clinical.database)
            .bind(clinical.floor)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// Whether the stored fence epoch is not the one the party store has now
/// (`party.access_fence_epoch_moved`), on `conn`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn epoch_moved(conn: &mut PgConnection) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT party.access_fence_epoch_moved()")
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// Moves the stored fence epoch, when it moved, on `conn`; whether it did.
///
/// The new epoch is the party store's now, ordered above `floor`, the order
/// of the clinical sentinel's epoch, and the sentinel is raised in it
/// (`party.access_fence_refresh_epoch`).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, and when the move cannot
/// take its lock within its `lock_timeout`.
pub async fn refresh_epoch(conn: &mut PgConnection, floor: i64) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT party.access_fence_refresh_epoch($1)")
            .bind(floor)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// The order of the clinical sentinel's epoch, on the clinical `conn`: the
/// floor of the next move, 0 before the first copy.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn clinical_floor(conn: &mut PgConnection) -> Result<i64, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(max(f.epoch_order), 0) FROM access_fence f \
         WHERE f.key = '\\x00000000000000000000000000000000'::bytea",
    )
    .fetch_one(&mut *conn)
    .await?)
}

/// The fences the clinical database has not seen, at most [`PAGE`], with
/// the epoch in force and its order.
#[derive(Debug, Default)]
pub struct Uncopied {
    /// The party store's fence epoch.
    pub epoch: i64,
    /// The order of that epoch, which a copy never lowers.
    pub epoch_order: i64,
    /// Each fence's party.
    pub parties: Vec<Uuid>,
    /// Each fence's digest.
    pub keys: Vec<Vec<u8>>,
    /// Each fence's revision.
    pub revisions: Vec<i64>,
    /// Each fence's transaction, as text.
    pub xacts: Vec<String>,
}

/// The rows [`uncopied`] reads at once.
pub const PAGE: i64 = 1000;

/// The fences the clinical database has not seen, on `conn`, with their
/// digests, from `ix_access_fence_party_uncopied`, the sentinel first.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn uncopied(conn: &mut PgConnection) -> Result<Uncopied, StorageError> {
    let rows: Vec<(Uuid, Vec<u8>, i64, String, i64, i64)> = sqlx::query_as(
        "SELECT f.party_id, access_fence_digest(f.party_id), f.revision, f.xact::text, m.epoch, \
                m.epoch_order \
         FROM access_fence_party f, access_fence_mode m WHERE f.copied < f.revision \
         ORDER BY f.party_id <> '00000000-0000-0000-0000-000000000000'::uuid, f.party_id \
         LIMIT $1",
    )
    .bind(PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Uncopied::default();
    for (party, key, revision, xact, epoch, epoch_order) in rows {
        out.epoch = epoch;
        out.epoch_order = epoch_order;
        out.parties.push(party);
        out.keys.push(key);
        out.revisions.push(revision);
        out.xacts.push(xact);
    }
    Ok(out)
}

/// Notes that the clinical database holds the fences of `copied`, on `conn`;
/// a fence raised since keeps its newer revision uncopied.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn copied(conn: &mut PgConnection, copied: &Uncopied) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE access_fence_party f SET copied = GREATEST(f.copied, d.revision) \
         FROM unnest($1::uuid[], $2::bigint[]) AS d (party_id, revision) \
         WHERE f.party_id = d.party_id",
    )
    .bind(&copied.parties)
    .bind(&copied.revisions)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Removes the fences of the erased parties `parties`, on the erasure
/// transaction `tx`, which raises the sentinel too.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn erase(tx: &mut PgConnection, parties: &[Uuid]) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM access_fence_party WHERE party_id = ANY($1)")
        .bind(parties)
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// Raises the sentinel for the running transaction `tx`, a change no party
/// names: a refill or an erasure, which every decision then checks; the rows
/// the transaction changes after it raise nothing more.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn everyone(tx: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query(
        "SELECT set_config('ferroehr.fence_everyone', pg_current_xact_id()::text, true), \
                party.access_fence_raise(ARRAY['00000000-0000-0000-0000-000000000000'::uuid])",
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

tokio::task_local! {
    /// Set when the running request changed a binding row a copy is read by.
    static CHANGED: AtomicBool;
}

/// Wakes this process's fence copier when a write outside a tracked scope
/// raised fences ([`changed`]), and when nothing else will copy them.
static COPIER: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Notes that the running request changed binding rows, so it answers only
/// once their fences are raised; outside a tracked scope, wakes this
/// process's copier, which raises them at once (#7002).
pub(crate) fn changed() {
    if CHANGED
        .try_with(|changed| changed.store(true, Ordering::Release))
        .is_err()
    {
        COPIER.notify_one();
    }
}

/// Whether the running task is inside a [`tracking`] scope, whose caller
/// raises the fences of what it changed.
pub(crate) fn tracked() -> bool {
    CHANGED.try_with(|_| ()).is_ok()
}

/// Waits until a write outside a tracked scope wakes the copier.
pub(crate) async fn copier_woken() {
    COPIER.notified().await;
}

/// Wakes the copier, so it copies what a writer could not.
pub(crate) fn wake_copier() {
    COPIER.notify_one();
}

/// Runs `fut`, returning its output and whether it changed binding rows.
pub fn tracking<F: Future>(fut: F) -> impl Future<Output = (F::Output, bool)> {
    CHANGED.scope(
        AtomicBool::new(false),
        fut.map(|output| {
            let changed = CHANGED.with(|changed| changed.load(Ordering::Acquire));
            (output, changed)
        }),
    )
}
