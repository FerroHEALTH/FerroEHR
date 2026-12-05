// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A TLS 1.3 peer that records the key exchange group each client agrees on.
//!
//! It offers only the groups a test names, so the test shows which group a
//! client FerroEHR builds negotiates (RFC 10024, RFC 8446 §4.2.7). [`KxPeer`]
//! listens on a loopback port with a self-signed certificate for `localhost`
//! minted when it starts, answers each completed handshake `204`, and records
//! the group after its first flight, so a client that then refuses the
//! certificate still shows the group it agreed on. [`crate::ml_dsa`] starts
//! the same peer over ML-DSA material and records whether the handshake
//! completed and which client certificate chain it was shown. No openEHR spec
//! governs test infrastructure: our own design.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rcgen::{CertificateParams, KeyPair};
use rustls::crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{NamedGroup, ServerConfig, ServerConnection};

/// How long [`KxPeer::agreed`] waits for a connection to be recorded, and
/// how long the peer waits on one read or write.
const RECORD_WAIT: Duration = Duration::from_secs(10);

/// Why the peer could not start.
#[derive(Debug, thiserror::Error)]
pub enum PeerError {
    /// The certificate could not be minted.
    #[error("the peer's certificate could not be minted")]
    Certificate(#[from] rcgen::Error),
    /// rustls refused the configuration.
    #[error("rustls refused the peer's configuration")]
    Config(#[from] rustls::Error),
    /// rustls refused the client certificate verifier.
    #[error("rustls refused the peer's client certificate verifier")]
    Verifier(#[from] rustls::server::VerifierBuilderError),
    /// The loopback port could not be bound.
    #[error("the peer could not bind a loopback port")]
    Io(#[from] std::io::Error),
}

/// What the peer saw of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    /// The key exchange group agreed on, `None` when none was.
    pub group: Option<NamedGroup>,
    /// Whether the handshake completed, so the client accepted the peer's
    /// certificate and the peer accepted the client's, when it asks for one.
    pub completed: bool,
    /// How many certificates the client presented: 0 when it presented none.
    pub client_certificates: usize,
}

/// A TLS 1.3 peer on a loopback port that offers only the groups it was
/// started with.
#[derive(Debug)]
pub struct KxPeer {
    address: SocketAddr,
    certificate: String,
    seen: Arc<Mutex<Vec<Handshake>>>,
}

impl KxPeer {
    /// Starts a peer that offers `groups`, in that order of preference.
    ///
    /// # Errors
    /// [`PeerError`] when the certificate, the configuration or the port
    /// cannot be made.
    pub fn start(groups: Vec<&'static dyn SupportedKxGroup>) -> Result<Self, PeerError> {
        let key = KeyPair::generate()?;
        let certificate =
            CertificateParams::new(vec![String::from("localhost")])?.self_signed(&key)?;
        let provider = CryptoProvider {
            kx_groups: groups,
            ..aws_lc_rs::default_provider()
        };
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(certificate.der().to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )?;
        Self::serving(config, certificate.pem())
    }

    /// Starts a peer over `config`, whose certificate is `certificate`, PEM.
    ///
    /// # Errors
    /// [`PeerError::Io`] when the port cannot be bound.
    pub(crate) fn serving(config: ServerConfig, certificate: String) -> Result<Self, PeerError> {
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve(Arc::clone(&config), stream, &record);
            }
        });
        Ok(Self {
            address,
            certificate,
            seen,
        })
    }

    /// The peer's address.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// The peer's certificate as PEM, for a client to trust.
    #[must_use]
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// The group of the `index`th connection, `None` when it agreed on none,
    /// waiting until that connection is recorded.
    ///
    /// # Errors
    /// The number of connections recorded when the `index`th was not recorded
    /// in time.
    pub fn agreed(&self, index: usize) -> Result<Option<NamedGroup>, usize> {
        self.handshake(index).map(|handshake| handshake.group)
    }

    /// What the peer saw of the `index`th connection, waiting until that
    /// connection is recorded.
    ///
    /// # Errors
    /// The number of connections recorded when the `index`th was not recorded
    /// in time.
    pub fn handshake(&self, index: usize) -> Result<Handshake, usize> {
        let deadline = Instant::now() + RECORD_WAIT;
        loop {
            let seen = self
                .seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(handshake) = seen.get(index) {
                return Ok(*handshake);
            }
            if Instant::now() >= deadline {
                return Err(seen.len());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Drives one connection and records what it saw into `record` once the
/// handshake ends; a client that refuses the certificate after the key
/// exchange still yields its group.
fn serve(config: Arc<ServerConfig>, mut stream: TcpStream, record: &Mutex<Vec<Handshake>>) {
    let push = |handshake: Handshake| {
        record
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(handshake);
    };
    let failed = Handshake {
        group: None,
        completed: false,
        client_certificates: 0,
    };
    let Ok(mut connection) = ServerConnection::new(config) else {
        push(failed);
        return;
    };
    let timeout = Some(RECORD_WAIT);
    if stream.set_read_timeout(timeout).is_err() || stream.set_write_timeout(timeout).is_err() {
        push(failed);
        return;
    }
    let mut handshake = Ok((0, 0));
    while connection.is_handshaking() && handshake.is_ok() {
        handshake = connection.complete_io(&mut stream);
    }
    push(Handshake {
        group: connection
            .negotiated_key_exchange_group()
            .map(SupportedKxGroup::name),
        completed: handshake.is_ok(),
        client_certificates: connection.peer_certificates().map_or(0, <[_]>::len),
    });
    if handshake.is_ok() {
        let mut tls = rustls::Stream::new(&mut connection, &mut stream);
        let mut request = [0_u8; 4096];
        if tls.read(&mut request).is_ok() {
            let answered = tls
                .write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n")
                .and_then(|()| tls.flush());
            if answered.is_ok() {
                tls.conn.send_close_notify();
                let _closed = tls.conn.complete_io(tls.sock);
            }
        }
    }
}
