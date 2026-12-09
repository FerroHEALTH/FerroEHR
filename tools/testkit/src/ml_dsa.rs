// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Synthetic TLS material whose every key is ML-DSA-65 (RFC 9881), and a
//! TLS 1.3 peer that presents it.
//!
//! [`MlDsaPki`] holds a CA, a server certificate it signed for `localhost`
//! and `127.0.0.1`, and a client certificate it signed. With no other key in
//! the material, a handshake over it can only sign and verify with ML-DSA
//! (the `mldsa65` TLS `SignatureScheme`, 0x0905). Every key is generated in
//! memory when a case runs, so no key is ever committed. No openEHR spec
//! governs test infrastructure: our own design.

use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    PKCS_ML_DSA_65,
};
use rustls::RootCertStore;
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::WebPkiClientVerifier;

use ferrohealth_server::test_peer::{KxPeer, PeerError};

/// Why the material or its peer could not be made.
#[derive(Debug, thiserror::Error)]
pub enum PkiError {
    /// A key or a certificate could not be minted.
    #[error("the ML-DSA material could not be minted")]
    Certificate(#[from] rcgen::Error),
    /// rustls refused the peer's configuration.
    #[error("rustls refused the peer's configuration")]
    Config(#[from] rustls::Error),
    /// rustls refused the client certificate verifier.
    #[error("rustls refused the peer's client certificate verifier")]
    Verifier(#[from] rustls::server::VerifierBuilderError),
    /// The peer could not start.
    #[error("the peer could not start")]
    Peer(#[from] PeerError),
}

/// A CA, the server certificate it signed and the client certificate it
/// signed, every key ML-DSA-65.
pub struct MlDsaPki {
    /// The CA's certificate, PEM.
    ca: String,
    /// The CA's certificate, DER.
    ca_der: CertificateDer<'static>,
    /// The server certificate, DER.
    server_certificate: CertificateDer<'static>,
    /// The server certificate, PEM.
    server_certificate_pem: String,
    /// The server key, PKCS #8 DER.
    server_key: Vec<u8>,
    /// The server key, PEM.
    server_key_pem: String,
    /// The client certificate, PEM.
    client_certificate: String,
    /// The client key, PEM.
    client_key: String,
}

impl std::fmt::Debug for MlDsaPki {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MlDsaPki").finish_non_exhaustive()
    }
}

impl MlDsaPki {
    /// Generates the CA, the server certificate (`serverAuth`) and the client
    /// certificate (`clientAuth`).
    ///
    /// # Errors
    /// [`PkiError::Certificate`] when a key or a certificate cannot be made.
    pub fn mint() -> Result<Self, PkiError> {
        let mut ca = CertificateParams::new(Vec::<String>::new())?;
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate_for(&PKCS_ML_DSA_65)?)?;
        let server_key = KeyPair::generate_for(&PKCS_ML_DSA_65)?;
        let mut server =
            CertificateParams::new(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])?;
        server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let server = server.signed_by(&server_key, &ca)?;
        let client_key = KeyPair::generate_for(&PKCS_ML_DSA_65)?;
        let mut client = CertificateParams::new(vec!["ferroehr.test".to_owned()])?;
        client.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let client = client.signed_by(&client_key, &ca)?;
        Ok(Self {
            ca: ca.pem(),
            ca_der: ca.der().clone(),
            server_certificate: server.der().clone(),
            server_certificate_pem: server.pem(),
            server_key: server_key.serialize_der(),
            server_key_pem: server_key.serialize_pem(),
            client_certificate: client.pem(),
            client_key: client_key.serialize_pem(),
        })
    }

    /// The CA's certificate, PEM: the trust root of both certificates.
    #[must_use]
    pub fn ca(&self) -> &str {
        &self.ca
    }

    /// The server certificate, PEM.
    #[must_use]
    pub fn server_certificate(&self) -> &str {
        &self.server_certificate_pem
    }

    /// The server key, PEM.
    #[must_use]
    pub fn server_key(&self) -> &str {
        &self.server_key_pem
    }

    /// The client certificate, PEM.
    #[must_use]
    pub fn client_certificate(&self) -> &str {
        &self.client_certificate
    }

    /// The client key, PEM.
    #[must_use]
    pub fn client_key(&self) -> &str {
        &self.client_key
    }

    /// The client certificate and its key in one PEM, the form of a
    /// `client_identity_file`.
    #[must_use]
    pub fn client_identity(&self) -> String {
        format!("{}{}", self.client_certificate, self.client_key)
    }

    /// Starts a TLS 1.3 peer that presents the server certificate and, with
    /// `client_auth`, requires a client certificate the CA signed.
    ///
    /// # Errors
    /// [`PkiError`] when the configuration or the port cannot be made.
    pub fn peer(&self, client_auth: bool) -> Result<KxPeer, PkiError> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let builder = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?;
        let builder = if client_auth {
            let mut roots = RootCertStore::empty();
            roots.add(self.ca_der.clone())?;
            let verifier =
                WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider).build()?;
            builder.with_client_cert_verifier(verifier)
        } else {
            builder.with_no_client_auth()
        };
        let config = builder.with_single_cert(
            vec![self.server_certificate.clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.server_key.clone())),
        )?;
        Ok(KxPeer::serving(config, self.ca.clone())?)
    }
}
