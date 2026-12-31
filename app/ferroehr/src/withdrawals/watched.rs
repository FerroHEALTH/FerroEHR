// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The watch a running server keeps over its two journals.
//!
//! Each act is copied, and while a journal takes none the store refuses the next one and
//! an operator is told. No openEHR spec governs it: our own design (#8361).

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, timeout};

use super::journal::JournalError;
use super::store::{CopyError, Standing, Store, Waits};
use crate::telemetry::indicators::WithdrawalJournalHealth;
use crate::telemetry::metrics::metrics;

/// How often the copier asks a store whether an act waits: one read of two tables
/// that are empty but for what waits. An act notifies nobody, so it costs nothing.
const ASKED: Duration = Duration::from_secs(1);
/// After how many times it looks at the journal as well, and how long a journal
/// that takes no act is left alone.
const LOOKED: u32 = 5;
/// How often the lines no backup needs any more are removed.
const FORGET: Duration = Duration::from_secs(3600);
/// How often every line is read, so that a damaged one is found while the other
/// copies of the journal are still there.
const VERIFIED: Duration = Duration::from_hours(24);

/// What a running server knows of its journals.
#[derive(Debug)]
pub struct Watched {
    stores: [Store; 2],
    /// What waits while a journal takes no act.
    behind: watch::Sender<Option<Waits>>,
    /// Whether the last full reading found a line that does not hold.
    damaged: Arc<AtomicBool>,
    /// How many erased EHRs are held for a person.
    held: Arc<AtomicU64>,
    keep_days: u16,
    /// When every line was last read.
    verified: Instant,
    /// When the old lines were last removed.
    forgot: Option<Instant>,
}

impl Watched {
    /// The watch over `stores`, whose lines were just read and stay `keep_days`, and one
    /// of which has `held` erased EHRs.
    #[must_use]
    pub fn new(stores: [Store; 2], keep_days: u16, held: u64) -> Self {
        Self {
            stores,
            behind: watch::Sender::default(),
            damaged: Arc::default(),
            held: Arc::new(AtomicU64::new(held)),
            keep_days,
            verified: Instant::now(),
            forgot: None,
        }
    }

    /// The stores it watches.
    #[must_use]
    pub const fn stores(&self) -> &[Store; 2] {
        &self.stores
    }

    /// The health of the journals, as the last look found it.
    #[must_use]
    pub fn health(&self) -> WithdrawalJournalHealth {
        WithdrawalJournalHealth::new(
            self.behind.subscribe(),
            Arc::clone(&self.damaged),
            Arc::clone(&self.held),
        )
    }

    /// Copies each withdrawal within a second of its commit, and ends when a store is
    /// found restored under the running server, with what to do.
    ///
    /// What waits is counted beside the copies, so a slow volume and a long reading of
    /// every line do not hide it.
    pub async fn run(mut self) -> String {
        let stores = self.stores.clone();
        let mut copying = pin!(self.copying());
        loop {
            let look = timeout(ASKED.saturating_mul(LOOKED), &mut copying);
            if let ((), Ok(apart)) = tokio::join!(count(&stores), look) {
                return apart;
            }
        }
    }

    /// [`Self::look`] again and again, until a store is found restored.
    async fn copying(&mut self) -> String {
        loop {
            if let Some(apart) = self.look().await {
                return apart;
            }
            for _ in 0..LOOKED {
                tokio::time::sleep(ASKED).await;
                if self.behind.borrow().is_none() && self.waits().await {
                    break;
                }
            }
        }
    }

    /// Copies what waits in each store and compares it with its journal; what to do when
    /// one was restored. While a journal cannot be written the clinical store refuses a
    /// new act.
    pub async fn look(&mut self) -> Option<String> {
        let mut behind: Option<Waits> = None;
        let mut held = Some(0_u64);
        for store in &self.stores {
            match compared(store).await {
                Ok(Standing::Even | Standing::Held { .. }) => {
                    let here = store.still_held().await;
                    if let Err(error) = &here {
                        tracing::warn!(error = %error, "the records that are held are not counted");
                    }
                    held = held
                        .zip(here.ok())
                        .map(|(all, here)| all.saturating_add(here));
                }
                Ok(apart) | Err(CopyError::Apart(apart)) => return Some(store.told(apart)),
                Err(error) => {
                    let waits = refuse(store, &error).await;
                    behind = Some(behind.unwrap_or_default().and(waits));
                    self.behind.send_replace(behind);
                }
            }
        }
        let before = self.behind.send_replace(behind);
        if behind.is_some() {
            return None;
        }
        // One that was not counted leaves the last count.
        if let Some(held) = held {
            self.held.store(held, Ordering::Release);
            metrics().withdrawals_held.record(held, &[]);
        }
        if before.is_some() {
            count(&self.stores).await;
        }
        if self.verified.elapsed() >= VERIFIED
            && let Some(whole) = self.whole().await
        {
            self.damaged.store(!whole, Ordering::Release);
            self.verified = Instant::now();
        }
        if self.forgot.is_none_or(|at| at.elapsed() >= FORGET) {
            self.forget().await;
            self.forgot = Some(Instant::now());
        }
        None
    }

    /// Whether every line of each journal still reads; `None` when one does not answer,
    /// which says nothing of its lines.
    async fn whole(&self) -> Option<bool> {
        let mut whole = true;
        for store in &self.stores {
            match store.verify().await {
                Ok(_) => {}
                Err(CopyError::Journal(JournalError::Unanswered)) => return None,
                Err(error) => {
                    whole = false;
                    tracing::error!(error = %error, "the journal of withdrawals does not read");
                }
            }
        }
        Some(whole)
    }

    /// Whether an act waits in a store; also when a store does not answer, which
    /// [`Self::look`] then says.
    async fn waits(&self) -> bool {
        for store in &self.stores {
            if store.waits().await.unwrap_or(true) {
                return true;
            }
        }
        false
    }

    /// Removes the lines that are older than every backup.
    async fn forget(&self) {
        let kept = jiff::SignedDuration::from_hours(i64::from(self.keep_days).saturating_mul(24));
        let before = jiff::Timestamp::now() - kept;
        for store in &self.stores {
            if let Err(error) = store.forget(before).await {
                tracing::warn!(error = %error, "old lines of the journal of withdrawals stay");
            }
        }
    }
}

/// Counts what waits in each of `stores`.
async fn count(stores: &[Store; 2]) {
    for store in stores {
        if let Err(error) = store.behind().await {
            tracing::warn!(error = %error, "what waits for the journal is not counted");
        }
    }
}

/// Has `store` refuse the next act, since its journal does not take one, and says how
/// many are in force and wait.
async fn refuse(store: &Store, error: &CopyError) -> Waits {
    if let Err(error) = store.set_refusing(true).await {
        tracing::error!(error = %error, "the store does not note that its journal takes no act");
    }
    let waits = store.behind().await.unwrap_or_else(|error| {
        tracing::error!(error = %error, "the store does not say what waits for its journal");
        Waits::default()
    });
    tracing::error!(
        error = %error,
        store = store.name(),
        journal = %store.dir().display(),
        acts = waits.acts,
        since = waits.since.map(tracing::field::display),
        "the journal of withdrawals cannot be written: what was withdrawn is in force and would be \
         lost with the database"
    );
    waits
}

/// Copies what waits in `store` and compares it with its journal.
async fn compared(store: &Store) -> Result<Standing, CopyError> {
    store.copy().await?;
    let standing = store.standing().await?;
    if matches!(standing, Standing::Even | Standing::Held { .. }) {
        store.set_refusing(false).await?;
    }
    Ok(standing)
}
