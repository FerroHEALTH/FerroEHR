// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[server.tls]` over ML-DSA certificates (RFC 9881): the listener FerroEHR
//! serves on (`ferrohealth_server::serve::run`) presents an ML-DSA-65
//! certificate and, with `client_auth = "required"`, admits a client whose
//! ML-DSA-65 certificate the `client_ca_file` CA signed, in TLS 1.3. Every key
//! of the material is ML-DSA-65, so a completed handshake can only have
//! signed and verified with ML-DSA (draft-ietf-tls-mldsa-06, the `mldsa65`
//! TLS `SignatureScheme` 0x0905 IANA assigns).

use std::sync::Arc;
use std::time::Duration;

use assert_fs::prelude::*;
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_server::section::{ClientAuth, ServerSection, TlsSection};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use testkit::ml_dsa::MlDsaPki;

/// Serves `/rest/status` over `[server.tls]` with the ML-DSA server pair and
/// the ML-DSA CA as the client CA, the client certificate required; returns
/// the bound port.
async fn serve(pki: &MlDsaPki, dir: &assert_fs::TempDir) -> u16 {
    let write = |name: &str, text: &str| {
        let file = dir.child(name);
        file.write_str(text).expect("a PEM is written");
        file.path().to_path_buf()
    };
    let tls = TlsSection {
        client_auth: ClientAuth::Required,
        client_ca_file: Some(write("client-ca.pem", pki.ca())),
        ..TlsSection::new(
            write("server.pem", pki.server_certificate()),
            write("server.key", pki.server_key()),
        )
    };
    ferrohealth_server::tls::server_config_of(&tls, ferrohealth_server::tls::TlsKeys::SERVER)
        .expect("the ML-DSA pair loads");
    let app = axum::Router::new().route("/rest/status", axum::routing::get(|| async { "OK" }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let section = ServerSection {
        tls: Some(tls),
        ..ServerSection::default()
    };
    tokio::spawn(async move {
        ferrohealth_server::serve::run(
            listener,
            app,
            &section,
            Lifecycle::default(),
            std::future::pending(),
        )
        .await
        .expect("tls server task");
    });
    port
}

/// The status a TLS 1.3 client trusting only the ML-DSA CA gets for `GET
/// /rest/status`, presenting the ML-DSA client certificate when `identity`;
/// `None` when the call fails.
async fn status(pki: &MlDsaPki, port: u16, identity: bool) -> Option<reqwest::StatusCode> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(pki.ca().as_bytes()).expect("the CA"))
        .expect("the CA is a root");
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .expect("TLS 1.3")
    .with_root_certificates(roots);
    let tls = if identity {
        let chain = vec![
            CertificateDer::from_pem_slice(pki.client_certificate().as_bytes())
                .expect("the client certificate"),
        ];
        let key =
            PrivateKeyDer::from_pem_slice(pki.client_key().as_bytes()).expect("the client key");
        builder
            .with_client_auth_cert(chain, key)
            .expect("the client identity")
    } else {
        builder.with_no_client_auth()
    };
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");
    client
        .get(format!("https://localhost:{port}/rest/status"))
        .send()
        .await
        .ok()
        .map(|answer| answer.status())
}

#[tokio::test]
async fn the_listener_presents_an_ml_dsa_certificate_and_admits_an_ml_dsa_client_certificate() {
    let pki = MlDsaPki::mint().expect("the material is minted");
    let dir = assert_fs::TempDir::new().expect("tempdir");
    let port = serve(&pki, &dir).await;
    assert_eq!(
        Some(reqwest::StatusCode::OK),
        status(&pki, port, true).await
    );
    assert_eq!(
        None,
        status(&pki, port, false).await,
        "the gate still refuses a client without a certificate"
    );
}
