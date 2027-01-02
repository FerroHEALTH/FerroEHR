// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The journal of withdrawals at the start and while the server runs
//! (`[recovery]`).
//!
//! A database that was restored brings back what was withdrawn since its
//! backup, so the server does not serve one until that is in force again. No
//! openEHR spec governs a restore: our own design (#8361).

use std::sync::Arc;

use anyhow::Context as _;
use ferroehr::config::FerroEhrConfig;
use ferroehr::db::domain::DomainPools;
use ferroehr::withdrawals::disk::Disk;
use ferroehr::withdrawals::journal::Journal;
use ferroehr::withdrawals::restore::keeps;
use ferroehr::withdrawals::store::{Standing, Store};
use ferroehr::withdrawals::watched::Watched;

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
    let compared = compared(config, pools).await?;
    if let Some((stores, standings)) = &compared {
        for (store, standing) in stores.iter().zip(standings) {
            anyhow::ensure!(*standing == Standing::Even, "{}", store.told(*standing));
        }
    }
    Ok(compared.map(|(stores, _)| stores))
}

/// The stores of an installation and how each stands to its journal, which begins here for
/// an empty one; `None` without `[recovery]` and without a journal.
async fn compared(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<([Store; 2], [Standing; 2])>> {
    let Some(stores) = stores(config, pools).await? else {
        for pool in [&pools.clinical, &pools.party] {
            anyhow::ensure!(keeps(pool).await?.is_none(), NOT_NAMED);
        }
        return Ok(None);
    };
    let mut standings = [Standing::Even; 2];
    for (store, standing) in stores.iter().zip(&mut standings) {
        store.begin().await?;
        *standing = store.standing().await?;
    }
    Ok(Some((stores, standings)))
}

/// The watch over the stores of a server that starts; `None` without `[recovery]`.
///
/// It starts as [`even`] says, and also where all a replay left are erased EHRs that are
/// held for a person: nobody is shown one, and every other patient is served.
///
/// # Errors
/// Those of [`even`], and a journal that does not take what waits.
pub async fn admitted(
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<Option<Watched>> {
    let compared = compared(config, pools).await?;
    let (Some(recovery), Some((stores, standings))) = (&config.recovery, compared) else {
        return Ok(None);
    };
    let mut held = 0_u64;
    for (store, standing) in stores.iter().zip(standings) {
        match standing {
            Standing::Even => {}
            Standing::Held { ehrs } => {
                tracing::warn!(held = ehrs, "{}", store.told(standing));
            }
            apart => anyhow::bail!("{}", store.told(apart)),
        }
        held = held.saturating_add(store.still_held().await?);
        store.copy().await?;
        store.register_documents().await?;
        let until = store.verify().await?;
        tracing::info!(
            store = store.name(),
            until = until.map(tracing::field::display),
            "the journal of withdrawals and the store agree; when both came back from copies of \
             one night, nothing here says what was withdrawn since"
        );
    }
    Ok(Some(Watched::new(stores, recovery.keep_days.get(), held)))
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
    let stores = watched.stores().clone();
    let mut watch = tokio::spawn(watched.run());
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
