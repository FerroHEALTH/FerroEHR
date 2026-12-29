// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The orphan sweep: deletes every blob no stored version references and
//! that is older than the grace period (#5957).
//!
//! A commit uploads its blobs before it takes a connection, so a commit that
//! fails after the upload leaves a blob nothing references. The sweep lists
//! the store, keeps every blob younger than `[record.multimedia] orphan_grace`
//! (an upload whose commit may still be running) and every blob `blob_ref`
//! names in either pseudonymisation domain, and deletes the rest. A write of
//! bytes already stored renews a blob older than half the grace period, so a
//! commit that deduplicates onto an old blob never loses it to the sweep. No
//! openEHR spec governs blob storage: our own design.
//!
//! [`delete_unreferenced`] is the one way a blob of a store in use is deleted,
//! by the sweep and after an erasure (#8703).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use ferroehr_ext::multimedia::blob::{BlobError, BlobKey, BlobStore, older_than};
use sqlx::PgPool;
use uuid::Uuid;

use super::missing::{MissingBlob, missing_in};
use crate::db::domain::DomainPools;
use crate::storage::blob_ref::Outcome;
use crate::storage::error::StorageError;
use crate::storage::{blob_ref, erasure};

/// How many URIs one reference query asks about.
const REFERENCE_BATCH: usize = 1000;

/// How old a note may be when the store is asked to delete: a request and its retries
/// then end within the ten minutes a deletion is waited for (#8703).
const NOTE_FRESH: Duration = Duration::from_mins(5);

/// How many blobs one collection notes at once.
const COLLECT_BATCH: usize = 100;

/// How many unfinished collections of a domain one round goes on with.
const UNFINISHED: i64 = 500;

/// Why a sweep stopped.
#[derive(Debug, thiserror::Error)]
pub enum SweepError {
    /// The blob store failed to list or delete.
    #[error("the multimedia blob store failed during the orphan sweep")]
    Store(#[from] BlobError),
    /// A reference read failed, so nothing was deleted on incomplete
    /// information.
    #[error("the blob references could not be read; nothing was deleted")]
    References(#[from] StorageError),
}

/// What a sweep found and, when it ran, deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Every blob of ours the store listed.
    pub listed: usize,
    /// Blobs kept because they are younger than the grace period, or their
    /// backend records no write time.
    pub too_young: usize,
    /// Blobs kept because a stored version references them.
    pub referenced: usize,
    /// The unreferenced blobs past the grace period, sorted.
    pub orphans: Vec<BlobKey>,
    /// How many of `orphans` the sweep deleted, less than all when a commit names one
    /// by then; zero on a dry run.
    pub deleted: usize,
    /// The stored versions that name a blob the store does not hold, which a sweep
    /// leaves as they are (#8703).
    pub missing: Vec<MissingBlob>,
    /// How many images versions name in another bucket than the store's, which were not
    /// looked for.
    pub elsewhere: usize,
}

/// Deletes those of `keys` no version of either domain names, and answers how many.
///
/// Each domain notes a blob as collected before the store is asked, so a commit that
/// names it either stands already, and the blob is kept, or is refused. A blob a
/// commit or another collection is at, or that was not asked for in time, stays
/// wanted for [`unfinished`].
///
/// # Errors
/// [`SweepError`] when a domain cannot be asked or the store fails; a delete whose end
/// is unknown leaves its notes, and nothing after it is asked for.
pub async fn delete_unreferenced(
    store: &BlobStore,
    (clinical, party): (&PgPool, &PgPool),
    keys: &[BlobKey],
) -> Result<usize, SweepError> {
    let mut deleted = 0;
    for batch in keys.chunks(COLLECT_BATCH) {
        let started = Instant::now();
        let noted = noted_in_both(store, (clinical, party), batch).await?;
        let (mut ended, mut postponed) = (Vec::new(), Vec::new());
        let mut failed = None;
        for note in noted {
            // A store that did not answer is not asked again in this round.
            let silent = failed.as_ref().is_some_and(|e: &BlobError| !e.is_refused());
            if silent || started.elapsed() > NOTE_FRESH {
                postponed.push(note);
                continue;
            }
            match store.delete(&note.key).await {
                Ok(()) => ended.push(note),
                Err(error) => {
                    if error.is_refused() {
                        postponed.push(note);
                    }
                    failed = Some(error);
                }
            }
        }
        deleted += ended.len();
        let of = |notes: &[Noted], pick: fn(&Noted) -> Uuid| notes.iter().map(pick).collect();
        let (clinical_ended, party_ended): (Vec<Uuid>, Vec<Uuid>) =
            (of(&ended, |n| n.clinical), of(&ended, |n| n.party));
        blob_ref::settle(clinical, Outcome::Gone, &clinical_ended).await?;
        blob_ref::settle(party, Outcome::Gone, &party_ended).await?;
        let (clinical_later, party_later): (Vec<Uuid>, Vec<Uuid>) =
            (of(&postponed, |n| n.clinical), of(&postponed, |n| n.party));
        blob_ref::settle(clinical, Outcome::Wanted, &clinical_later).await?;
        blob_ref::settle(party, Outcome::Kept, &party_later).await?;
        if let Some(error) = failed {
            return Err(error.into());
        }
    }
    Ok(deleted)
}

/// A blob both domains have noted as collected.
struct Noted {
    key: BlobKey,
    clinical: Uuid,
    party: Uuid,
}

/// Those of `keys` that both domains noted, which no version names any more; a note
/// only one of them made is taken back.
///
/// # Errors
/// [`SweepError::References`] when a domain cannot be asked.
async fn noted_in_both(
    store: &BlobStore,
    (clinical, party): (&PgPool, &PgPool),
    keys: &[BlobKey],
) -> Result<Vec<Noted>, SweepError> {
    let uris: Vec<String> = keys.iter().map(|key| store.uri_for(key)).collect();
    let mut notes = BTreeMap::new();
    let mut held = Vec::new();
    for asked in blob_ref::collect(clinical, &uris).await? {
        match asked.note {
            Some(note) => {
                notes.insert(asked.uri, note);
            }
            None if asked.held => held.push(asked.uri),
            None => {}
        }
    }
    blob_ref::forget(party, &held).await?;
    let uris: Vec<String> = notes.keys().cloned().collect();
    let asked = match blob_ref::collect(party, &uris).await {
        Ok(asked) => asked,
        Err(error) => {
            let notes: Vec<Uuid> = notes.into_values().collect();
            blob_ref::settle(clinical, Outcome::Wanted, &notes).await?;
            return Err(error.into());
        }
    };
    let (mut both, mut kept, mut busy) = (Vec::new(), Vec::new(), Vec::new());
    for asked in asked {
        let Some(clinical) = notes.remove(&asked.uri) else {
            continue;
        };
        match (asked.note, store.key_from_uri(&asked.uri)) {
            (Some(party), Some(key)) => both.push(Noted {
                key,
                clinical,
                party,
            }),
            _ if asked.held => kept.push(clinical),
            _ => busy.push(clinical),
        }
    }
    blob_ref::settle(clinical, Outcome::Kept, &kept).await?;
    blob_ref::settle(clinical, Outcome::Wanted, &busy).await?;
    Ok(both)
}

/// Goes on with the collections nobody finished: what an erasure left when the server
/// stopped, a store or a domain did not answer, or a commit was at the blob. Answers
/// how many blobs it deleted.
///
/// # Errors
/// As [`delete_unreferenced`].
pub async fn unfinished(
    store: &BlobStore,
    (clinical, party): (&PgPool, &PgPool),
) -> Result<usize, SweepError> {
    let mut keys = BTreeSet::new();
    for pool in [clinical, party] {
        let uris = blob_ref::unfinished(pool, UNFINISHED).await?;
        keys.extend(uris.iter().filter_map(|uri| store.key_from_uri(uri)));
    }
    let keys: Vec<BlobKey> = keys.into_iter().collect();
    delete_unreferenced(store, (clinical, party), &keys).await
}

/// One sweep over a store and the two domains whose versions reference it.
#[derive(Debug, Clone)]
pub struct Sweep {
    store: BlobStore,
    clinical: PgPool,
    party: PgPool,
    grace: Duration,
}

impl Sweep {
    /// The sweep of `store`, judged against the references in `pools`.
    #[must_use]
    pub fn new(store: BlobStore, pools: &DomainPools, grace: Duration) -> Self {
        Self {
            store,
            clinical: pools.clinical.clone(),
            party: pools.party.clone(),
            grace,
        }
    }

    /// What a sweep would delete; deletes nothing.
    ///
    /// # Errors
    /// [`SweepError`] when the listing or a reference read fails.
    pub async fn plan(&self) -> Result<SweepReport, SweepError> {
        let listing = self.store.content_listing().await?;
        let mut report = SweepReport {
            listed: listing.len(),
            ..SweepReport::default()
        };
        let held: BTreeSet<BlobKey> = listing.iter().map(|(key, _)| *key).collect();
        for pool in [&self.clinical, &self.party] {
            let found = missing_in(&self.store, pool, &held).await?;
            report.missing.extend(found.missing);
            report.elsewhere += found.elsewhere;
        }
        let mut aged = Vec::new();
        for (key, written) in listing {
            // NOTE: a backend with no write time cannot prove an upload finished; only a zero grace takes it.
            let old = match written {
                Some(written) => older_than(written, self.grace),
                None => self.grace.is_zero(),
            };
            if old {
                aged.push(key);
            } else {
                report.too_young += 1;
            }
        }
        let referenced = self.referenced(&aged).await?;
        for key in aged {
            if referenced.contains(&key) {
                report.referenced += 1;
            } else {
                report.orphans.push(key);
            }
        }
        Ok(report)
    }

    /// Deletes every orphan [`Self::plan`] finds and reports them.
    ///
    /// # Errors
    /// [`SweepError`] when the listing, a reference read or a delete fails;
    /// the blobs deleted before a failed delete stay deleted, and a second
    /// run finishes the rest.
    pub async fn run(&self) -> Result<SweepReport, SweepError> {
        let mut report = self.plan().await?;
        let pools = (&self.clinical, &self.party);
        report.deleted = delete_unreferenced(&self.store, pools, &report.orphans).await?;
        tracing::info!(
            listed = report.listed,
            referenced = report.referenced,
            too_young = report.too_young,
            deleted = report.deleted,
            missing = report.missing.len(),
            elsewhere = report.elsewhere,
            "multimedia orphan sweep"
        );
        Ok(report)
    }

    /// The keys of `keys` a stored version references, in either domain.
    async fn referenced(&self, keys: &[BlobKey]) -> Result<BTreeSet<BlobKey>, SweepError> {
        let mut found = BTreeSet::new();
        for batch in keys.chunks(REFERENCE_BATCH) {
            let uris: Vec<String> = batch.iter().map(|key| self.store.uri_for(key)).collect();
            for pool in [&self.clinical, &self.party] {
                for uri in erasure::referenced_blob_uris(pool, &uris).await? {
                    if let Some(key) = self.store.key_from_uri(&uri) {
                        found.insert(key);
                    }
                }
            }
        }
        Ok(found)
    }
}
