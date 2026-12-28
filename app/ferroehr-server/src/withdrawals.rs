// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The journal of withdrawals at the start and while the server runs
//! (`[recovery]`).
//!
//! A database that was restored brings back what was withdrawn since its
//! backup, so the server does not serve one until that is in force again. No
//! openEHR spec governs a restore: our own design (#8361).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use ferroehr::config::FerroEhrConfig;
use ferroehr::db::domain::{Domain, DomainPools};
use ferroehr::policy_register::listen::Listened;
use ferroehr::telemetry::indicators::WithdrawalJournalHealth;
use ferroehr::withdrawals::journal::Journal;
use ferroehr::withdrawals::store::{CHANNEL, CopyError, Standing, Store};
use ferrohealth_health::registry::HealthIndicator;
use tokio::task::JoinHandle;

/// How long the copier waits for a store to wake it. It looks at the journal then
/// as well, and copies what a lost notification left.
const EVERY: Duration = Duration::from_secs(5);

/// The clinical and the party store with their journals; `None` without
/// `[recovery]`.
///
/// # Errors
/// The key file does not read or holds no key, or the directory is absent.
pub async fn stores(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<[Store; 2]>> {
    let Some(recovery) = &config.recovery else {
        return Ok(None);
    };
    let key = tokio::fs::read_to_string(&recovery.key_file)
        .await
        .context("reading [recovery] key_file")?;
    let root = recovery.journal_dir.clone();
    let [clinical, party] = tokio::task::spawn_blocking(move || {
        anyhow::Ok([
            Journal::open(&root, "clinical", &key)?,
            Journal::open(&root, "party", &key)?,
        ])
    })
    .await?
    .context("opening [recovery] journal_dir")?;
    Ok(Some([
        Store::new(pools.clinical.clone(), Arc::new(clinical)),
        Store::new(pools.party.clone(), Arc::new(party)),
    ]))
}

/// Begins the journal of each store, refuses one that was restored, and returns
/// the watch over them; `None` without `[recovery]`.
///
/// # Errors
/// Those of [`stores`], and a store that does not stand even with its journal.
pub async fn admitted(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<Watched>> {
    let (Some(recovery), Some(stores)) = (&config.recovery, stores(config, pools).await?) else {
        return Ok(None);
    };
    for store in &stores {
        store.begin().await?;
        let standing = store.standing().await?;
        anyhow::ensure!(standing == Standing::Even, "{}", store.told(standing));
        store.copy().await?;
    }
    Ok(Some(Watched::new(stores, recovery.keep_days.get())))
}

/// The channels the server listens on for `watched`, whose health it adds to
/// `indicators`.
#[must_use]
pub fn heard(
    watched: Option<&Watched>,
    indicators: &mut Vec<Arc<dyn HealthIndicator>>,
) -> Vec<Arc<Listened>> {
    let Some(watched) = watched else {
        return Vec::new();
    };
    let behind = Arc::clone(&watched.behind);
    indicators.push(Arc::new(WithdrawalJournalHealth::new(behind)));
    watched.heard.to_vec()
}

/// Runs `serving` to its end, or until a store of `watched` is found restored.
///
/// # Errors
/// That of `serving`, and what to do about a restored store.
pub async fn beside<T, E>(
    watched: Option<Watched>,
    serving: impl Future<Output = Result<T, E>>,
) -> anyhow::Result<T>
where
    E: Into<anyhow::Error>,
{
    let Some(watched) = watched else {
        return serving.await.map_err(Into::into);
    };
    let mut watch = watched.spawn();
    tokio::select! {
        served = serving => {
            watch.abort();
            served.map_err(Into::into)
        }
        apart = &mut watch => {
            anyhow::bail!(apart.context("watching the journal of withdrawals")?)
        }
    }
}

/// How often the lines no backup needs any more are removed.
const FORGET: Duration = Duration::from_secs(3600);

/// What a running server knows of its journal.
#[derive(Debug)]
pub struct Watched {
    stores: [Store; 2],
    /// The wake of each store: a withdrawal notifies it when it is committed.
    heard: [Arc<Listened>; 2],
    /// Whether an act waits that the journal does not take.
    behind: Arc<AtomicBool>,
    keep_days: u16,
}

impl Watched {
    /// The watch over `stores`, whose lines stay `keep_days`.
    fn new(stores: [Store; 2], keep_days: u16) -> Self {
        Self {
            stores,
            heard: [Domain::Clinical, Domain::Party]
                .map(|domain| Arc::new(Listened::new(CHANNEL, domain))),
            behind: Arc::default(),
            keep_days,
        }
    }

    /// Copies each withdrawal as soon as it is committed. While the journal
    /// cannot be written the clinical store refuses a new one; a store found
    /// restored under the running server ends the task with what to do.
    fn spawn(self) -> JoinHandle<String> {
        tokio::spawn(async move {
            let mut forgot: Option<tokio::time::Instant> = None;
            loop {
                let [clinical, party] = &self.heard;
                let seen = (clinical.notifications(), party.notifications());
                let mut behind = false;
                for store in &self.stores {
                    match look(store).await {
                        Ok(Standing::Even) => {}
                        Ok(apart) | Err(CopyError::Apart(apart)) => return store.told(apart),
                        Err(error) => {
                            behind = true;
                            refuse(store, &error).await;
                        }
                    }
                }
                self.behind.store(behind, Ordering::Release);
                if !behind && forgot.is_none_or(|at| at.elapsed() >= FORGET) {
                    self.forget().await;
                    forgot = Some(tokio::time::Instant::now());
                }
                tokio::select! {
                    _ = clinical.notified_after(seen.0, EVERY) => {}
                    _ = party.notified_after(seen.1, EVERY) => {}
                }
            }
        })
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

/// Says that the journal of `store` does not take an act, and has the store
/// refuse the next one.
async fn refuse(store: &Store, error: &CopyError) {
    tracing::error!(
        error = %error,
        "the journal of withdrawals cannot be written: what was withdrawn is in force and would be \
         lost with the database"
    );
    if let Err(error) = store.set_refusing(true).await {
        tracing::error!(error = %error, "the store does not note that");
    }
}

/// Copies what waits in `store` and compares it with its journal.
async fn look(store: &Store) -> Result<Standing, CopyError> {
    store.copy().await?;
    let standing = store.standing().await?;
    if standing == Standing::Even {
        store.set_refusing(false).await?;
    }
    Ok(standing)
}
