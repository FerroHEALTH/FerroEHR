// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ITI-20 ATX: FHIR Feed (`[audit.fhir_feed]`): `ihe-atna`'s
//! [`FeedRepository`] sending through [`Feed`], the endpoint's own
//! [`OutboundClient`] behind `ihe-atna`'s `FeedClient`, which carries
//! the feed's IHE IUA bearer token on each request and renews it once on a
//! `401` (RFC 6750 §3.1), and the [`StoreOutbox`] `ihe-atna`'s forwarders
//! deliver the feed and the syslog route from.
//!
//! The store is each sink's outbox: the sink delivers each log in id order
//! from its cursor up to the delivery frontier, and the cursor moves once the
//! repository accepted a record ([`crate::system_log::store::outbox`]). A
//! record the repository refused, or one that cannot be rendered, is parked
//! in the store, counted in the sink's quarantined depth, which the
//! `audit_delivery` indicator reads, and logged at `ERROR` by its id; it
//! stays until an operator retries or dismisses it (no specification governs
//! where a refused record waits: our own design).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrohealth_smart::client::outbound::{OutboundClient, SendError};
use ferrohealth_smart::config::ServerTls;
use http::Method;
use http::header::CONTENT_TYPE;
use ihe_atna::atna::feed::{FeedAnswer, FeedClient, FeedRepository, FeedSendError};
use ihe_atna::atna::forwarder::{Failure, Outbox, OutboxError};
use ihe_atna::atna::spool::{Depth, Stored};
use secrecy::SecretSlice;
use tokio::sync::Notify;

use crate::system_log::AuditError;
use crate::system_log::config::FhirFeedConfig;
use crate::system_log::store::AuditStore;
use crate::system_log::store::delivery::status::DeliveryFailure;
use crate::system_log::store::delivery::{Due, Parked, Sink};
use crate::system_log::store::outbox::Delivered;

/// Why the feed's client last sent nothing or had no answer, which
/// `ihe-atna` leaves to the client ([`Failure::Transport`]).
#[derive(Debug, Clone, Default)]
pub(super) struct Unsent(Arc<Mutex<Option<DeliveryFailure>>>);

impl Unsent {
    fn note(&self, reason: DeliveryFailure) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason);
    }

    fn take(&self) -> Option<DeliveryFailure> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// The class of `error`, a request that got no answer.
fn unsent(error: &reqwest::Error) -> DeliveryFailure {
    if error.is_timeout() {
        DeliveryFailure::Timeout
    } else if tls_refused(error) {
        DeliveryFailure::TlsHandshake
    } else if error.is_connect() {
        DeliveryFailure::Connection
    } else {
        DeliveryFailure::NotSent
    }
}

/// Whether a TLS error stands in the causes of `error`. An I/O error names
/// the error it wraps apart from its source, so both are followed.
fn tls_refused(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(error) = cause {
        if error.is::<rustls::Error>() {
            return true;
        }
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            let Some(inner) = io.get_ref() else {
                return false;
            };
            cause = Some(inner);
        } else {
            cause = error.source();
        }
    }
    false
}

/// The class the store keeps of a `failure` the forwarder reports; `unsent`
/// holds the reason of one it leaves to the client.
fn class_of(failure: Failure, unsent: &Unsent) -> DeliveryFailure {
    match failure {
        Failure::Connect => DeliveryFailure::Connection,
        Failure::Handshake => DeliveryFailure::TlsHandshake,
        Failure::Timeout => DeliveryFailure::Timeout,
        Failure::Write => DeliveryFailure::Write,
        Failure::Credentials => DeliveryFailure::Credentials,
        Failure::Status(status) => DeliveryFailure::Status(status),
        _ => unsent.take().unwrap_or(DeliveryFailure::NotSent),
    }
}

/// The repository `config` names, over `ferrohealth-smart`'s outbound client
/// of `[audit.fhir_feed.endpoint]`, noting in `reason` why it sent nothing.
///
/// # Errors
/// [`AuditError::Transport`] when the endpoint is refused or the URL is not an
/// `http(s)` URL; boot validation refuses an incomplete table first.
pub(super) fn repository(
    config: &FhirFeedConfig,
    reason: Unsent,
) -> Result<FeedRepository, AuditError> {
    let client = OutboundClient::build(&config.endpoint, "audit.fhir_feed.endpoint", &ServerTls)
        .map_err(|e| AuditError::Transport(Box::new(e)))?;
    let base = client.url().clone();
    let between_rounds = Duration::from(client.retry().max_backoff);
    let cleartext = base.scheme() == "http";
    let client: Arc<dyn FeedClient> = Arc::new(Feed(client, reason));
    // NOTE: an `http` feed opens the `plaintext_audit_feed` deployment gap, which
    // production refuses unless it is accepted by name.
    if cleartext {
        FeedRepository::cleartext(&base, client, between_rounds)
    } else {
        FeedRepository::new(&base, client, between_rounds)
    }
    .map_err(|e| AuditError::Transport(Box::new(e)))
}

/// The FHIR Feed's client: the endpoint's own outbound client, with its TLS,
/// timeouts, IUA bearer token and its renewal, and the tries of one round (no
/// specification governs the seam: `ihe-atna`'s design).
struct Feed(OutboundClient, Unsent);

#[async_trait::async_trait]
impl FeedClient for Feed {
    fn authorizes(&self) -> bool {
        self.0.authorization().is_some()
    }

    async fn post(
        &self,
        url: &url::Url,
        content_type: &'static str,
        body: &[u8],
    ) -> Result<FeedAnswer, FeedSendError> {
        let answer = self
            .0
            .send(&Method::POST, url, |request| {
                request
                    .header(CONTENT_TYPE, content_type)
                    .body(body.to_vec())
            })
            .await
            .map_err(|error| match error {
                SendError::Transport(error) => {
                    self.1.note(unsent(&error));
                    FeedSendError::Transport(Box::new(error.without_url()))
                }
                other => FeedSendError::Credentials(Box::new(other)),
            })?;
        let status = answer.status();
        // NOTE: RFC 9110 §10.2.3, the answer keeps the repository's Retry-After for the next try.
        let headers = answer.headers().clone();
        let body = answer.bytes().await.map_err(|error| {
            self.1.note(unsent(&error));
            FeedSendError::Transport(Box::new(error.without_url()))
        })?;
        Ok(FeedAnswer::new(status, &headers, body.to_vec()))
    }
}

/// The local audit store as one sink's outbox.
#[derive(Debug)]
pub(super) struct StoreOutbox {
    store: AuditStore,
    /// The sink the outbox delivers to.
    sink: Sink,
    /// The syslog frame writer, for the syslog route.
    framer: Option<ihe_atna::atna::syslog::Sender>,
    /// Woken by the chainer after it chained records.
    notify: Arc<Notify>,
    /// How long to wait for a wake before reading the store again.
    idle: Duration,
    /// The records awaiting delivery at the last read.
    waiting: AtomicUsize,
    /// The records parked at the last read.
    parked: AtomicUsize,
    /// Why the feed's client last sent nothing, for the FHIR Feed.
    unsent: Unsent,
}

impl StoreOutbox {
    /// The outbox of `sink` over `store`, woken by `notify`, reading the
    /// store again at least every `idle`.
    pub(super) fn new(store: AuditStore, sink: Sink, notify: Arc<Notify>, idle: Duration) -> Self {
        Self {
            store,
            sink,
            framer: None,
            notify,
            idle,
            waiting: AtomicUsize::new(0),
            parked: AtomicUsize::new(0),
            unsent: Unsent::default(),
        }
    }

    /// This outbox reading in `unsent` why the feed's client sent nothing.
    pub(super) fn with_reason(self, unsent: Unsent) -> Self {
        Self { unsent, ..self }
    }

    /// The outbox of the syslog route, whose frames `framer` writes.
    pub(super) fn syslog(
        store: AuditStore,
        framer: ihe_atna::atna::syslog::Sender,
        notify: Arc<Notify>,
        idle: Duration,
    ) -> Self {
        Self {
            framer: Some(framer),
            ..Self::new(store, Sink::Syslog, notify, idle)
        }
    }

    /// The bytes the forwarder sends of `delivered`.
    fn message(&self, delivered: Delivered) -> Result<SecretSlice<u8>, OutboxError> {
        match (delivered, &self.framer) {
            (Delivered::Document(document), _) => serde_json::to_vec(&document)
                .map(SecretSlice::from)
                .map_err(|e| OutboxError(Box::new(e))),
            (Delivered::Message(at, xml), Some(framer)) => Ok(framer.frame(at, &xml)),
            (Delivered::Message(..), None) => Err(OutboxError(
                "a syslog message reached an outbox with no frame writer".into(),
            )),
        }
    }
}

/// The record the forwarder's `sequence` names.
fn owed_of(sequence: u64) -> Result<Due, OutboxError> {
    Due::of_sequence(sequence)
        .ok_or_else(|| OutboxError("a delivery sequence names no record".into()))
}

/// The forwarder's error for a store failure.
fn outbox_error(error: AuditError) -> OutboxError {
    OutboxError(Box::new(error))
}

impl StoreOutbox {
    /// Parks `owed` with `reason`, counted and logged at `ERROR` by its id.
    async fn park(&self, owed: Due, reason: Parked) -> Result<(), OutboxError> {
        self.store
            .park(self.sink, owed, reason)
            .await
            .map_err(outbox_error)?;
        self.parked.fetch_add(1, Ordering::Relaxed);
        crate::telemetry::metrics::metrics().atna_audit_parked.add(
            1,
            &[
                opentelemetry::KeyValue::new("sink", self.sink.as_str()),
                opentelemetry::KeyValue::new("reason", reason.as_str()),
            ],
        );
        Ok(())
    }
}

#[async_trait::async_trait]
impl Outbox for StoreOutbox {
    async fn oldest(&self) -> Result<Option<Stored>, OutboxError> {
        let (owed, delivered) = loop {
            let (next, waiting) = self
                .store
                .next_owed(self.sink)
                .await
                .map_err(outbox_error)?;
            self.waiting.store(
                usize::try_from(waiting.owed).unwrap_or(usize::MAX),
                Ordering::Relaxed,
            );
            self.parked.store(
                usize::try_from(waiting.parked).unwrap_or(usize::MAX),
                Ordering::Relaxed,
            );
            let Some((owed, rendered)) = next else {
                return Ok(None);
            };
            match rendered {
                Ok(delivered) => break (owed, delivered),
                Err(e) => {
                    tracing::error!(
                        sink = self.sink.as_str(),
                        chain = owed.chain.as_str(),
                        record = owed.id,
                        error = %crate::error::ErrorChain::new(&e),
                        "ATNA audit delivery: the record cannot be rendered; it is parked until \
                         an operator retries or dismisses it"
                    );
                    self.park(owed, Parked::Unrenderable).await?;
                }
            }
        };
        let sequence = owed.sequence().map_err(outbox_error)?;
        let message = self.message(delivered)?;
        Ok(Some(Stored { sequence, message }))
    }

    async fn stored(&self) {
        tokio::select! {
            () = self.notify.notified() => {}
            () = tokio::time::sleep(self.idle) => {}
        }
    }

    async fn remove(&self, sequence: u64) -> Result<(), OutboxError> {
        let owed = owed_of(sequence)?;
        self.store
            .mark_delivered(self.sink, owed)
            .await
            .map_err(outbox_error)
    }

    async fn quarantine(&self, sequence: u64) -> Result<(), OutboxError> {
        let owed = owed_of(sequence)?;
        tracing::error!(
            sink = self.sink.as_str(),
            chain = owed.chain.as_str(),
            record = owed.id,
            "ATNA audit delivery: the repository refused the record; it is parked until an \
             operator retries or dismisses it"
        );
        self.park(owed, Parked::Refused).await
    }

    async fn failed(&self, failure: Failure) {
        let failure = class_of(failure, &self.unsent);
        if let Err(error) = self.store.note_failure(self.sink, failure).await {
            tracing::warn!(
                sink = self.sink.as_str(),
                class = failure.as_str(),
                error = %crate::error::ErrorChain::new(&error),
                "ATNA audit delivery: the failed attempt could not be noted for the operator"
            );
        }
    }

    fn depth(&self) -> Depth {
        let quarantined = self.parked.load(Ordering::Relaxed);
        Depth {
            messages: self.waiting.load(Ordering::Relaxed) + quarantined,
            bytes: 0,
            quarantined,
        }
    }

    fn is_durable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TLS error is found behind the I/O errors that wrap it, and another
    /// I/O error is none.
    #[test]
    fn a_tls_error_is_found_in_the_causes() {
        let refused = rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        let wrapped = std::io::Error::other(std::io::Error::other(refused));
        assert!(tls_refused(&wrapped));
        let down = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert!(!tls_refused(&down));
        assert!(!tls_refused(&std::io::Error::other(down)));
    }

    /// Each class the forwarder reports is the class the store keeps, and one
    /// it leaves to the client is the client's, once.
    #[test]
    fn a_failure_left_to_the_client_takes_the_clients_reason() {
        let unsent = Unsent::default();
        for (failure, class) in [
            (Failure::Connect, DeliveryFailure::Connection),
            (Failure::Handshake, DeliveryFailure::TlsHandshake),
            (Failure::Timeout, DeliveryFailure::Timeout),
            (Failure::Write, DeliveryFailure::Write),
            (Failure::Credentials, DeliveryFailure::Credentials),
            (Failure::Status(429), DeliveryFailure::Status(429)),
        ] {
            assert_eq!(class_of(failure, &unsent), class);
        }
        unsent.note(DeliveryFailure::TlsHandshake);
        assert_eq!(
            class_of(Failure::Transport, &unsent),
            DeliveryFailure::TlsHandshake
        );
        assert_eq!(
            class_of(Failure::Transport, &unsent),
            DeliveryFailure::NotSent
        );
    }
}
