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
use ferroehr::db::domain::DomainPools;
use ferroehr::telemetry::indicators::WithdrawalJournalHealth;
use ferroehr::withdrawals::disk::Disk;
use ferroehr::withdrawals::journal::{Journal, JournalError};
use ferroehr::withdrawals::restore::keeps;
use ferroehr::withdrawals::store::{CopyError, Standing, Store, Waits};
use ferrohealth_health::registry::HealthIndicator;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// How often the copier asks a store whether an act waits: one read of two tables
/// that are empty but for what waits. An act notifies nobody, so it costs nothing.
const ASKED: Duration = Duration::from_secs(1);

/// After how many times it looks at the journal as well, and how long a journal
/// that takes no act is left alone.
const LOOKED: u32 = 5;

/// Said of a database that keeps a journal the configuration does not name.
const NOT_NAMED: &str = "this database keeps a journal of withdrawals and the configuration has \
     no [recovery] table, so nothing is served: if the database was restored, erased records, \
     opt-outs and ended accesses are back and nobody would be told. Put [recovery] back with the \
     journal_dir and the key_file it had. To keep no journal any more, run `ferroehr recovery \
     accept-gap --operator NAME`";

/// The clinical and the party store with their journals; `None` without
/// `[recovery]`.
///
/// # Errors
/// The key file does not read or holds no key, or the directory is absent or does not
/// answer.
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
    let [clinical, party] = Disk::default()
        .run(move || {
            Ok([
                Journal::open(&root, "clinical", &key)?,
                Journal::open(&root, "party", &key)?,
            ])
        })
        .await
        .context("opening [recovery] journal_dir")?;
    let mapping = Arc::new(crate::party_binding::mapping(config)?);
    Ok(Some([
        Store::new(
            pools.clinical.clone(),
            Arc::new(clinical),
            Arc::clone(&mapping),
        ),
        Store::new(pools.party.clone(), Arc::new(party), mapping),
    ]))
}

/// The stores of an installation that may be served or worked on.
///
/// The journal of an empty one begins here, and one that was restored, or of which nobody can tell, is
/// refused. `None` without `[recovery]`, which a database that keeps a journal refuses:
/// whoever left the table out would serve a restored one and never know.
///
/// # Errors
/// Those of [`stores`], a store that does not stand even with its journal, and one that
/// keeps a journal nobody named.
pub async fn even(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<[Store; 2]>> {
    let Some(stores) = stores(config, pools).await? else {
        for pool in [&pools.clinical, &pools.party] {
            anyhow::ensure!(keeps(pool).await?.is_none(), NOT_NAMED);
        }
        return Ok(None);
    };
    for store in &stores {
        store.begin().await?;
        let standing = store.standing().await?;
        anyhow::ensure!(standing == Standing::Even, "{}", store.told(standing));
    }
    Ok(Some(stores))
}

/// The watch over the stores of a server that starts ([`even`]); `None` without
/// `[recovery]`.
///
/// # Errors
/// Those of [`even`], and a journal that does not take what waits.
pub async fn admitted(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<Watched>> {
    let (Some(recovery), Some(stores)) = (&config.recovery, even(config, pools).await?) else {
        return Ok(None);
    };
    for store in &stores {
        store.copy().await?;
        let until = store.verify().await?;
        tracing::info!(
            store = store.name(),
            until = until.map(tracing::field::display),
            "the journal of withdrawals and the store agree; when both came back from copies of \
             one night, nothing here says what was withdrawn since"
        );
    }
    Ok(Some(Watched::new(stores, recovery.keep_days.get())))
}

/// Copies what an operator's command withdrew, which no server may be there to do, to
/// the `stores` that keep a journal.
/// What the journal does not take waits for the next start.
pub(crate) async fn copied(stores: Option<&[Store; 2]>) {
    for store in stores.into_iter().flatten() {
        if let Err(error) = store.copy().await {
            tracing::error!(error = %error, "the last withdrawals wait for the next start");
        }
    }
}

/// The health of the journal of `watched`.
#[must_use]
pub fn health(watched: &Watched) -> Arc<dyn HealthIndicator> {
    Arc::new(WithdrawalJournalHealth::new(
        watched.behind.subscribe(),
        Arc::clone(&watched.damaged),
    ))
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
    let stores = watched.stores.clone();
    let mut watch = watched.spawn();
    tokio::select! {
        served = serving => {
            watch.abort();
            // What was done in the last second is copied before the server ends.
            copied(Some(&stores)).await;
            served.map_err(Into::into)
        }
        apart = &mut watch => {
            anyhow::bail!(apart.context("watching the journal of withdrawals")?)
        }
    }
}

/// How often the lines no backup needs any more are removed.
const FORGET: Duration = Duration::from_secs(3600);

/// How often every line is read, so that a damaged one is found while the other
/// copies of the journal are still there.
const VERIFIED: Duration = Duration::from_hours(24);

/// What a running server knows of its journal.
#[derive(Debug)]
pub struct Watched {
    stores: [Store; 2],
    /// What waits while a journal takes no act.
    behind: watch::Sender<Option<Waits>>,
    /// Whether the last full reading found a line that does not hold.
    damaged: Arc<AtomicBool>,
    keep_days: u16,
}

impl Watched {
    /// The watch over `stores`, whose lines stay `keep_days`.
    fn new(stores: [Store; 2], keep_days: u16) -> Self {
        Self {
            stores,
            behind: watch::Sender::default(),
            damaged: Arc::default(),
            keep_days,
        }
    }

    /// Copies each withdrawal within a second of its commit. While the journal
    /// cannot be written the clinical store refuses a new one; a store found
    /// restored under the running server ends the task with what to do.
    fn spawn(self) -> JoinHandle<String> {
        tokio::spawn(async move {
            let mut forgot: Option<tokio::time::Instant> = None;
            let mut verified = tokio::time::Instant::now();
            loop {
                let mut behind: Option<Waits> = None;
                for store in &self.stores {
                    match look(store).await {
                        Ok(Standing::Even) => {}
                        Ok(apart) | Err(CopyError::Apart(apart)) => return store.told(apart),
                        Err(error) => {
                            let waits = refuse(store, &error).await;
                            behind = Some(behind.unwrap_or_default().and(waits));
                            self.behind.send_replace(behind);
                        }
                    }
                }
                self.behind.send_replace(behind);
                if behind.is_none()
                    && verified.elapsed() >= VERIFIED
                    && let Some(whole) = self.verified().await
                {
                    self.damaged.store(!whole, Ordering::Release);
                    verified = tokio::time::Instant::now();
                }
                if behind.is_none() && forgot.is_none_or(|at| at.elapsed() >= FORGET) {
                    self.forget().await;
                    forgot = Some(tokio::time::Instant::now());
                }
                for _ in 0..LOOKED {
                    tokio::time::sleep(ASKED).await;
                    if behind.is_none() && self.waits().await {
                        break;
                    }
                }
            }
        })
    }

    /// Whether every line of each journal still reads; `None` when one does not answer,
    /// which says nothing of its lines.
    async fn verified(&self) -> Option<bool> {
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
    /// [`look`] then says.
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
async fn look(store: &Store) -> Result<Standing, CopyError> {
    store.copy().await?;
    let standing = store.standing().await?;
    if standing == Standing::Even {
        store.set_refusing(false).await?;
    }
    Ok(standing)
}
