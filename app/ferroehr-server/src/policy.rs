// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operational policy a replica holds in memory from boot, and the
//! listener sessions that keep every copy fresh.
//!
//! The policy registers and the controller's access policy are read before
//! the listeners take traffic; until a session connects, every request reads
//! the store. No openEHR spec governs operational policy: our own design.

use std::sync::Arc;

use anyhow::Context as _;
use ferroehr::config::FerroEhrConfig;
use ferroehr::party_binding::grants::live::relays::RelayGrantsHealth;
use ferroehr::policy_register::listen::{Listened, Listeners};
use ferroehr::service::FerroEhrService;
use ferroehr::telemetry::indicators::{LogRetentionHealth, PolicyListenersHealth};
use ferrohealth_health::registry::HealthIndicator;

/// Reads the operational-policy registers and the access policy, and starts
/// the access policy's refresher.
///
/// # Errors
/// The policy store did not answer.
pub async fn read(service: &FerroEhrService) -> anyhow::Result<()> {
    service
        .read_policy_registers()
        .await
        .context("reading the operational-policy registers")?;
    service
        .read_access_policy()
        .await
        .context("reading the access policy")?;
    service.access_policy().spawn_refresher();
    Ok(())
}

/// The health of the policy this replica holds: its listeners, the relay grants and how
/// long the access log is kept.
#[must_use]
pub fn health(service: &FerroEhrService) -> [Arc<dyn HealthIndicator>; 3] {
    [
        Arc::new(PolicyListenersHealth::new(service.policy_listeners())),
        Arc::new(RelayGrantsHealth::new(Arc::clone(service.grants()))),
        Arc::new(LogRetentionHealth::new(Arc::clone(service.access_policy()))),
    ]
}

/// Starts one `LISTEN` session per database for every listened channel, so
/// a write on any replica reaches this one; how many sessions that took.
///
/// The channels are every copy this replica holds, the access fence copier's,
/// and the ITI-93 applier's when `pmir` is set.
///
/// Waits for every session to connect, at most `[database] acquire_timeout`
/// in all, so no first request reads every copy from the store; a session
/// that does not connect in time is warned about and keeps trying in the
/// background. No openEHR spec governs this: our own design (#5774).
///
/// # Errors
/// A listener DSN does not parse.
pub async fn listen(
    service: &FerroEhrService,
    config: &FerroEhrConfig,
    pmir: bool,
) -> anyhow::Result<u32> {
    let mut listened: Vec<Arc<Listened>> = service
        .policy_listeners()
        .into_iter()
        .map(|(_, listened)| listened)
        .collect();
    if pmir {
        listened.push(Arc::clone(service.pmir_listened()));
    }
    let listeners =
        Listeners::new(&config.database, &listened).context("reading the listener DSNs")?;
    let sessions = u32::try_from(listeners.sessions()).unwrap_or(u32::MAX);
    listeners.spawn();
    let within = config.database.acquire_timeout.get();
    let connected = tokio::time::timeout(within, async {
        for copy in &listened {
            copy.listening_within(within).await;
        }
    })
    .await
    .is_ok_and(|()| listened.iter().all(|copy| copy.is_listening()));
    if !connected {
        for copy in listened.iter().filter(|copy| !copy.is_listening()) {
            tracing::warn!(
                channel = copy.channel(),
                "the policy listener did not connect before the server serves; every request \
                 reads that policy from the database until it does"
            );
        }
    }
    Ok(sessions)
}
