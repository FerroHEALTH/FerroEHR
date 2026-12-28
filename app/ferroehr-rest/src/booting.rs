// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The API listener while the server boots.
//!
//! A boot applies migrations and brings the store to this release before the
//! first request, which a large store can make longer than an orchestrator waits
//! for a new process. So the listener answers the health routes from the start:
//! liveness `200`, readiness and the summary `503` in the phase `booting`, and
//! every other route `503`. No openEHR spec governs a boot: our own design.

use std::net::SocketAddr;

use axum::Router;
use axum::http::StatusCode;
use ferrohealth_config::units::Duration;
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::Registry;
use ferrohealth_server::health::{Health, routes};
use ferrohealth_server::section::ServerSection;
use ferrohealth_server::serve::{Drained, ServeError, run};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// How long an open request may hold the address back from the API.
const HAND_OVER: Duration = Duration::from_secs(1);

/// The listener of a booting server, until [`Booting::finish`].
#[derive(Debug)]
pub struct Booting {
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    served: JoinHandle<Result<Drained, ServeError>>,
}

impl Booting {
    /// Listens where `section` says the API is served, with its TLS.
    ///
    /// # Errors
    /// [`ServeError::Io`] when the address cannot be bound.
    pub async fn listen(section: &ServerSection) -> Result<Self, ServeError> {
        let listener = TcpListener::bind(section.listen).await?;
        let address = listener.local_addr()?;
        // NOTE: our own design, `run` moves the lifecycle it is given to serving, and
        // readiness here has to stay withdrawn, so the routes read one of their own.
        let health = Health::new(Registry::default(), Lifecycle::default());
        let base = section.base_path.as_str();
        let served = if base.is_empty() {
            routes(health)
        } else {
            Router::new().nest(base, routes(health))
        };
        let app = served.fallback(async || StatusCode::SERVICE_UNAVAILABLE);
        let section = ServerSection {
            drain_delay: Duration::ZERO,
            shutdown_timeout: HAND_OVER,
            ..section.clone()
        };
        let (stop, stopped) = oneshot::channel();
        let served = tokio::spawn(async move {
            let signal = async move {
                let _stopped: bool = stopped.await.is_ok();
            };
            run(listener, app, &section, Lifecycle::default(), signal).await
        });
        Ok(Self {
            address,
            stop,
            served,
        })
    }

    /// The address it listens on.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Closes the listener, so the API can take its address.
    ///
    /// # Errors
    /// The [`ServeError`] the listener ended with.
    pub async fn finish(self) -> Result<(), ServeError> {
        // A listener that ended by itself has no receiver left; its outcome says why.
        drop(self.stop);
        self.served.await.map_err(ServeError::Listener)??;
        Ok(())
    }
}
