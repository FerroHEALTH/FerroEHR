// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The forwarders of the configured sinks: where each delivers, how it is
//! started on the audit runtime, and the sampler that moves its counts onto
//! the metrics. A slim build has no sink. No openEHR spec governs audit
//! delivery: our own design.

#[cfg(feature = "fhir")]
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(feature = "fhir")]
use std::time::Duration;

#[cfg(feature = "fhir")]
use ihe_atna::atna::forwarder::{Forwarder, Outbox, Status};
use tokio::sync::Notify;

use super::Delivery;
#[cfg(feature = "fhir")]
use super::background::Background;
#[cfg(feature = "fhir")]
use crate::system_log::AuditError;
#[cfg(feature = "fhir")]
use crate::system_log::config::AuditConfig;
#[cfg(feature = "fhir")]
use crate::system_log::store::AuditStore;
#[cfg(feature = "fhir")]
use crate::system_log::store::delivery::Sink;
#[cfg(feature = "fhir")]
use crate::system_log::store::delivery::status::Destination;

/// The running forwarders of the configured sinks.
#[derive(Default)]
pub(super) struct Sinks {
    pub(super) deliveries: Vec<Delivery>,
    /// What the chainer wakes once it chained records.
    pub(super) woken: Vec<Arc<Notify>>,
    pub(super) clearings: Vec<ferrohealth_server::revocation::Clearing>,
}

/// Where each sink `config` names delivers.
///
/// # Errors
/// The errors of [`crate::system_log::destination::destinations`].
#[cfg(feature = "fhir")]
pub(super) async fn destinations(
    config: &AuditConfig,
) -> Result<BTreeMap<Sink, Destination>, AuditError> {
    let config = config.clone();
    // NOTE: our own design, a client identity may be a file, so it is read off the runtime's workers.
    tokio::task::spawn_blocking(move || crate::system_log::destination::destinations(&config))
        .await
        .map_err(|e| AuditError::Transport(Box::new(e)))?
}

/// Starts the forwarder of each sink `config` names on `background`,
/// delivering from `behind`.
///
/// # Errors
/// [`AuditError`] when a sink's transport cannot be established.
#[cfg(feature = "fhir")]
pub(super) async fn start(
    background: &Background,
    config: &AuditConfig,
    behind: &AuditStore,
) -> Result<Sinks, AuditError> {
    let mut sinks = Sinks::default();
    if let Some(syslog) = &config.syslog {
        let notify = Arc::new(Notify::new());
        let (forwarder, clearing) = crate::system_log::syslog::forwarder(
            syslog,
            config.server_host.as_deref().unwrap_or_default(),
            config.source_id(),
            behind.clone(),
            Arc::clone(&notify),
        )
        .await?;
        sinks
            .deliveries
            .push(deliver(background, "syslog", &forwarder));
        sinks.clearings.extend(clearing);
        sinks.woken.push(notify);
    }
    if let Some(fhir_feed) = &config.fhir_feed {
        use crate::system_log::feed::{StoreOutbox, Unsent, repository};
        let unsent = Unsent::default();
        let arr = repository(fhir_feed, unsent.clone())?;
        let notify = Arc::new(Notify::new());
        let idle = Duration::max(fhir_feed.poll_interval.get(), Duration::from_millis(100));
        let outbox = StoreOutbox::new(behind.clone(), Sink::FhirFeed, Arc::clone(&notify), idle)
            .with_reason(unsent);
        sinks.deliveries.push(deliver(
            background,
            "fhir_feed",
            &Forwarder::fhir_feed_from(outbox, arr),
        ));
        sinks.woken.push(notify);
    }
    Ok(sinks)
}

/// Spawns `forwarder` onto the audit runtime as the delivery of `sink`, with
/// the sampler that moves its delivered and retried counts onto the metrics.
#[cfg(feature = "fhir")]
fn deliver<O: Outbox + 'static>(
    background: &Background,
    sink: &'static str,
    forwarder: &Arc<Forwarder<O>>,
) -> Delivery {
    let join = background.spawn(Arc::clone(forwarder).run());
    let reader = Arc::clone(forwarder);
    let stopper = Arc::clone(forwarder);
    let sampled = Arc::clone(forwarder);
    drop(background.spawn(sample(sink, move || sampled.status())));
    Delivery {
        sink,
        status: Arc::new(move || reader.status()),
        stop: Arc::new(move || stopper.stop()),
        join,
    }
}

/// How often a forwarder's counts move onto the metrics.
#[cfg(feature = "fhir")]
const SAMPLE_INTERVAL: Duration = Duration::from_secs(15);

/// Moves the delivered and retried counts of `status` onto
/// `atna_audit_sent` and `atna_audit_send_failed` as they grow, until the
/// runtime ends the task.
#[cfg(feature = "fhir")]
#[expect(
    clippy::infinite_loop,
    reason = "a detached sampler ended by the runtime, as the reaper is"
)]
async fn sample(sink: &'static str, status: impl Fn() -> Status + Send + 'static) {
    let mut seen = status();
    loop {
        tokio::time::sleep(SAMPLE_INTERVAL).await;
        let now = status();
        let metrics = crate::telemetry::metrics::metrics();
        let label = [opentelemetry::KeyValue::new("sink", sink)];
        metrics
            .atna_audit_sent
            .add(now.delivered.saturating_sub(seen.delivered), &label);
        metrics
            .atna_audit_send_failed
            .add(now.retries.saturating_sub(seen.retries), &label);
        seen = now;
    }
}
