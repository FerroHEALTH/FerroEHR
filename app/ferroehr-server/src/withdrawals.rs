// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The journal of withdrawals at the start and while the server runs
//! (`[recovery]`).
//!
//! A database that was restored brings back what was withdrawn since its
//! backup, so the server does not serve one until that is in force again. No
//! openEHR spec governs a restore: our own design (#8361).

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use ferroehr::config::FerroEhrConfig;
use ferroehr::db::domain::DomainPools;
use ferroehr::withdrawals::journal::Journal;
use ferroehr::withdrawals::store::{CopyError, Standing, Store};
use tokio::task::JoinHandle;

/// How often the acts that wait are copied and the journal is looked at.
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

/// Begins the journal of each store and refuses one that was restored.
///
/// # Errors
/// A store does not stand even with its journal, or one of the two fails.
pub async fn admit(stores: &[Store]) -> anyhow::Result<()> {
    for store in stores {
        store.begin().await?;
        let standing = store.standing().await?;
        anyhow::ensure!(standing == Standing::Even, "{}", refusal(standing));
        store.copy().await?;
    }
    Ok(())
}

/// What the server says when it does not serve a store that stands so.
#[must_use]
pub fn refusal(standing: Standing) -> String {
    match standing {
        Standing::Even => "the store and its journal of withdrawals agree".to_owned(),
        Standing::Restored { store, journal } => format!(
            "this database was restored: it ends at line {store} of the journal of withdrawals, \
             which goes on to line {journal}. Erasures, restrictions, opt-outs and ended accesses \
             of these lines are not in force here, so nothing is served"
        ),
        Standing::JournalBehind {
            store,
            journal,
            until,
        } => {
            let since = until.map_or_else(|| "its beginning".to_owned(), |until| until.to_string());
            format!(
                "[recovery] journal_dir ends at line {journal} and this database names line \
                 {store}: the directory is another one or an older copy. Nobody can say from it \
                 what was withdrawn since {since}, so nothing is served"
            )
        }
        Standing::Forked { number } => format!(
            "line {number} of [recovery] journal_dir is not the one this database wrote: two \
             databases use one directory, so nothing is served"
        ),
        Standing::Owed { acts } => format!(
            "a replay after a restore left {acts} withdrawals that are not in force, so nothing is \
             served"
        ),
    }
}

/// Copies what waits every [`EVERY`]. While the journal cannot be written the
/// clinical store refuses a new withdrawal; a store found restored under the
/// running server ends the task with what [`refusal`] says.
#[must_use]
pub fn watch(stores: [Store; 2]) -> JoinHandle<String> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(EVERY);
        loop {
            ticks.tick().await;
            for store in &stores {
                match look(store).await {
                    Ok(Standing::Even) => {}
                    Ok(apart) | Err(CopyError::Apart(apart)) => return refusal(apart),
                    Err(error) => {
                        tracing::error!(
                            error = %error,
                            "the journal of withdrawals cannot be written: what was withdrawn is \
                             in force and would be lost with the database"
                        );
                        if let Err(error) = store.set_refusing(true).await {
                            tracing::error!(error = %error, "the store does not note that");
                        }
                    }
                }
            }
        }
    })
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
