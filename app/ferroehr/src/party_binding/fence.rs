// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party side of the access fences (#6851, #6854).
//!
//! A change of a binding row a copy is read by notes the parties the copies
//! key it by in `access_fence_pending`, and its transaction takes the next
//! fence revision at its commit (`party/0011`). The clinical database knows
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
    pub fn digest(&self, party: Uuid) -> Vec<u8> {
        let mut mac = self.mac.clone();
        mac.update(party.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .take(DIGEST)
            .copied()
            .collect()
    }
}

/// The key of the fence digests in force, on the party connection `conn`:
/// the newest generation, or a new first one drawn from the operating
/// system's random source when the store holds none (`rand::rngs::OsRng`,
/// <https://docs.rs/rand/0.8/rand/rngs/struct.OsRng.html>).
///
/// # Errors
/// [`StorageError`] when the store does not answer, or when the operating
/// system's random source fails.
pub async fn key(conn: &mut PgConnection) -> Result<FenceKey, StorageError> {
    if let Some(key) = stored(conn).await? {
        return Ok(key);
    }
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
        "INSERT INTO access_fence_key (generation, key, inner_pad, outer_pad) \
         VALUES (1, $1, $2, $3) ON CONFLICT (generation) DO NOTHING",
    )
    .bind(key.as_slice())
    .bind(pad(0x36))
    .bind(pad(0x5c))
    .execute(&mut *conn)
    .await?;
    stored(conn)
        .await?
        .ok_or(StorageError::FenceKey("was written and cannot be read"))
}

/// The newest stored key; `None` when the store holds none.
async fn stored(conn: &mut PgConnection) -> Result<Option<FenceKey>, StorageError> {
    let key: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT k.key FROM access_fence_key k ORDER BY k.generation DESC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?;
    key.map(|key| {
        <[u8; 32]>::try_from(key.as_slice())
            .map(|key| FenceKey::new(&key))
            .map_err(|_| StorageError::FenceKey("is not 32 bytes"))
    })
    .transpose()
}

/// Sets whether this party database raises its fences through the clinical
/// door, from the database `clinical` the clinical pool serves (its system
/// identifier and name), on `conn`; whether it does.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn set_mode(
    conn: &mut PgConnection,
    clinical: &(String, String),
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT party.access_fence_set_mode($1, $2)")
            .bind(&clinical.0)
            .bind(&clinical.1)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// The fences committed transactions raised and nobody copied yet, at most
/// [`PAGE`], oldest first.
#[derive(Debug, Default)]
pub struct Pending {
    /// Each row's party, the key the store holds it under.
    pub parties: Vec<Uuid>,
    /// Each row's transaction, as text.
    pub xacts: Vec<String>,
    /// Each row's digest.
    pub keys: Vec<Vec<u8>>,
    /// Each row's fence revision.
    pub revisions: Vec<i64>,
}

/// The rows [`pending`] reads at once.
pub const PAGE: i64 = 1000;

/// The committed fences no one copied yet, on `conn`, with their digests.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn pending(conn: &mut PgConnection) -> Result<Pending, StorageError> {
    let rows: Vec<(Uuid, String, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT p.party_id, p.xact::text, access_fence_digest(p.party_id), p.revision \
         FROM access_fence_pending p WHERE p.revision IS NOT NULL \
         ORDER BY p.xact LIMIT $1",
    )
    .bind(PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Pending::default();
    for (party, xact, key, revision) in rows {
        out.parties.push(party);
        out.xacts.push(xact);
        out.keys.push(key);
        out.revisions.push(revision);
    }
    Ok(out)
}

/// Deletes the rows of `copied`, on `conn`, once their fences are raised.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn copied(conn: &mut PgConnection, copied: &Pending) -> Result<(), StorageError> {
    sqlx::query(
        "DELETE FROM access_fence_pending p \
         USING unnest($1::uuid[], $2::text[]::xid8[]) AS d (party_id, xact) \
         WHERE p.party_id = d.party_id AND p.xact = d.xact",
    )
    .bind(&copied.parties)
    .bind(&copied.xacts)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Notes the sentinel for the running transaction `tx`, a change no party
/// names: a refill or an erasure, which every decision then checks; the
/// rows the transaction changes after it note nothing more.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn everyone(tx: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO access_fence_pending (party_id, xact) \
         SELECT '00000000-0000-0000-0000-000000000000', pg_current_xact_id() \
         FROM (SELECT set_config('ferroehr.fence_everyone', pg_current_xact_id()::text, true)) s \
         ON CONFLICT DO NOTHING",
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

tokio::task_local! {
    /// Set when the running request changed a binding row a copy is read by.
    static CHANGED: AtomicBool;
}

/// Notes that the running request changed binding rows, so it answers only
/// once their fences are raised.
pub(crate) fn changed() {
    // NOTE: tokio LocalKey::try_with, outside a tracked request the reconciler raises the fences.
    match CHANGED.try_with(|changed| changed.store(true, Ordering::Release)) {
        Ok(()) | Err(_) => {}
    }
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
