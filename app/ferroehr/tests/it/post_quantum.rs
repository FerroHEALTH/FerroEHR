// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The key exchange of the outbound HTTPS clients FerroEHR builds: each
//! offers the hybrid X25519MLKEM768 (RFC 10024) first, then X25519, P-256
//! and P-384, agrees on X25519MLKEM768 with a peer that has it, and on the
//! classical group a peer without it picks. The outbound integration client
//! is the one the ITI-20 feed, the PIXm query, the PMIR subscription and the
//! viewer build with `OutboundClient::build`; the S3 client is the
//! multimedia store's own. The peer's certificate is trusted by no root, so
//! each call ends after the key exchange. The outbound integration client
//! also verifies an ML-DSA chain (RFC 9881) to its trust roots and presents
//! an ML-DSA client identity.

use std::sync::Arc;

use ferroehr_ext::multimedia::blob::backend::{BackendSettings, S3Settings};
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore, BlobStoreParams, Limits};
use ferrohealth_server::test_peer::KxPeer;
use ferrohealth_smart::client::outbound::OutboundClient;
use ferrohealth_smart::config::ServerTls;
use ferrohealth_smart::config::endpoint::EndpointSection;
use rustls::NamedGroup;
use rustls::crypto::SupportedKxGroup;
use rustls::crypto::aws_lc_rs::kx_group;

/// The groups every client offers, in the order of
/// `ferrohealth_server::tls::provider`.
const FAMILY_OFFER: [NamedGroup; 4] = [
    NamedGroup::X25519MLKEM768,
    NamedGroup::X25519,
    NamedGroup::secp256r1,
    NamedGroup::secp384r1,
];

/// The peer groups of the two cases: one that offers the hybrid after the
/// classical group, so the client's preference decides, and one that offers
/// no hybrid.
fn peers() -> [(Vec<&'static dyn SupportedKxGroup>, NamedGroup); 2] {
    [
        (
            vec![kx_group::X25519, kx_group::X25519MLKEM768],
            NamedGroup::X25519MLKEM768,
        ),
        (vec![kx_group::X25519], NamedGroup::X25519),
    ]
}

/// The groups the first connection to `peer` offered, and the group it
/// agreed on.
fn seen(peer: &KxPeer) -> (Vec<NamedGroup>, Option<NamedGroup>) {
    (
        peer.offered(0).expect("the connection is recorded"),
        peer.agreed(0).expect("the connection is recorded"),
    )
}

/// What the outbound integration client offered `peer` and agreed on.
async fn seen_by_the_outbound_client(peer: &KxPeer) -> (Vec<NamedGroup>, Option<NamedGroup>) {
    let url = format!("https://{}/", peer.address());
    let endpoint = EndpointSection {
        url: ferrohealth_secret::secret_url::SecretUrl::new(&url),
        ..EndpointSection::default()
    };
    let client = OutboundClient::build(&endpoint, "terminology.endpoint", &ServerTls)
        .expect("the client builds");
    let answer = client.http().get(&url).send().await;
    assert!(
        answer.is_err(),
        "the peer's certificate is trusted by no root"
    );
    seen(peer)
}

/// What the multimedia store's S3 client offered `peer` and agreed on.
async fn seen_by_the_s3_client(peer: &KxPeer) -> (Vec<NamedGroup>, Option<NamedGroup>) {
    let store = BlobStore::from_params(BlobStoreParams {
        backend: BackendSettings::S3(S3Settings {
            endpoint: Some(
                url::Url::parse(&format!("https://{}/", peer.address())).expect("a URL"),
            ),
            bucket: "openehr-multimedia".to_owned(),
            region: "us-east-1".to_owned(),
            access_key_id: None,
            secret_access_key: None,
            allow_http: false,
        }),
        limits: Limits::default(),
    })
    .expect("the store builds");
    let answer = store.exists(&BlobKey::of(b"post-quantum")).await;
    assert!(
        answer.is_err(),
        "the peer's certificate is trusted by no root"
    );
    seen(peer)
}

#[tokio::test]
async fn the_outbound_client_prefers_x25519mlkem768_and_falls_back_to_x25519() {
    for (groups, want) in peers() {
        let peer = KxPeer::start(groups).expect("the peer starts");
        assert_eq!(
            (FAMILY_OFFER.to_vec(), Some(want)),
            seen_by_the_outbound_client(&peer).await
        );
    }
}

#[tokio::test]
async fn the_s3_client_prefers_x25519mlkem768_and_falls_back_to_x25519() {
    // NOTE: ferrohealth-server `run::Run`; the run path installs the family provider as the
    // process default before the S3 client is built.
    drop(rustls::crypto::CryptoProvider::install_default(
        Arc::unwrap_or_clone(ferrohealth_server::tls::provider()),
    ));
    for (groups, want) in peers() {
        let peer = KxPeer::start(groups).expect("the peer starts");
        assert_eq!(
            (FAMILY_OFFER.to_vec(), Some(want)),
            seen_by_the_s3_client(&peer).await
        );
    }
}

/// A binary with no argument of its own, for the run path test.
#[derive(Debug, clap::Parser)]
struct Cli {}

// NOTE: rustls 0.23.49 `server/hs.rs`; a rustls server picks the group of the lowest
// `NamedGroup::rank` both sides support, so P-384 here, whatever order the client offers.
#[test]
fn the_s3_client_over_the_run_path_falls_back_to_a_classical_group() {
    let peer = KxPeer::start(vec![
        kx_group::SECP384R1,
        kx_group::X25519,
        kx_group::SECP256R1,
    ])
    .expect("the peer starts");
    let code = ferrohealth_server::run::Run::new("ferroehr").run(["ferroehr"], |_: Cli| async {
        assert_eq!(
            (FAMILY_OFFER.to_vec(), Some(NamedGroup::secp384r1)),
            seen_by_the_s3_client(&peer).await
        );
        Ok(std::process::ExitCode::SUCCESS)
    });
    assert_eq!(std::process::ExitCode::SUCCESS, code);
}

// NOTE: RFC 9881 and draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0905); every key on
// both sides is ML-DSA-65, so the handshake can only have signed and verified with ML-DSA.
#[tokio::test]
async fn the_outbound_client_verifies_an_ml_dsa_chain_and_presents_an_ml_dsa_identity() {
    use assert_fs::prelude::*;
    let pki = testkit::ml_dsa::MlDsaPki::mint().expect("the material is minted");
    let peer = pki.peer(true).expect("the peer starts");
    let dir = assert_fs::TempDir::new().expect("a temp dir");
    let ca = dir.child("ca.pem");
    ca.write_str(pki.ca()).expect("the CA is written");
    let identity = dir.child("identity.pem");
    identity
        .write_str(&pki.client_identity())
        .expect("the identity is written");
    let url = format!("https://localhost:{}/", peer.address().port());
    let endpoint = EndpointSection {
        url: ferrohealth_secret::secret_url::SecretUrl::new(&url),
        tls: ferrohealth_config::tls::TlsClientSection {
            client_identity_file: Some(identity.path().to_path_buf()),
            trust_roots_without_revocation_file: Some(ca.path().to_path_buf()),
            ..ferrohealth_config::tls::TlsClientSection::default()
        },
        ..EndpointSection::default()
    };
    let client = OutboundClient::build(&endpoint, "terminology.endpoint", &ServerTls)
        .expect("the client builds");
    let answer = client
        .http()
        .get(&url)
        .send()
        .await
        .expect("the peer answers");
    assert_eq!(reqwest::StatusCode::NO_CONTENT, answer.status());
    let seen = peer.handshake(0).expect("the connection is recorded");
    assert!(seen.completed, "{seen:?}");
    assert_eq!(1, seen.client_certificates, "{seen:?}");
}

// NOTE: RFC 9881; on Linux, the release target, rustls-platform-verifier 0.7.1 verifies with webpki
// over the provider's algorithms and reads its roots from SSL_CERT_FILE, so an ML-DSA chain verifies.
#[cfg(target_os = "linux")]
mod platform_root {
    use std::process::Command;

    use ferrohealth_smart::client::outbound::OutboundClient;
    use ferrohealth_smart::config::ServerTls;
    use ferrohealth_smart::config::endpoint::EndpointSection;
    use testkit::ml_dsa::MlDsaPki;

    /// Names the port of the peer the child half reaches, and asks the child
    /// to run.
    const CHILD: &str = "FERROEHR_PLATFORM_ROOT_PORT";

    /// The child half: the outbound integration client with no trust roots,
    /// so the peer's chain goes to the platform verifier, whose roots are
    /// what `SSL_CERT_FILE` names.
    #[tokio::test]
    #[ignore = "the child half of the_platform_verifier_verifies_an_ml_dsa_chain, run in its own process"]
    #[expect(
        clippy::disallowed_methods,
        reason = "the parent hands the child the peer's port in the environment of the process \
                  it spawns; the child reads no FerroEHR configuration"
    )]
    async fn platform_root_child() {
        let Ok(port) = std::env::var(CHILD) else {
            return;
        };
        let url = format!("https://localhost:{port}/");
        let endpoint = EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(&url),
            ..EndpointSection::default()
        };
        let client = OutboundClient::build(&endpoint, "terminology.endpoint", &ServerTls)
            .expect("the client builds");
        let answer = client
            .http()
            .get(&url)
            .send()
            .await
            .expect("the peer answers");
        assert_eq!(reqwest::StatusCode::NO_CONTENT, answer.status());
    }

    /// Runs the child half against a peer serving `pki`'s chain with
    /// `SSL_CERT_FILE` naming `root`; whether the child passed, and whether
    /// the peer's handshake completed.
    async fn child_against(pki: &MlDsaPki, root: &str) -> (bool, bool) {
        use assert_fs::prelude::*;
        let peer = pki.peer(false).expect("the peer starts");
        let dir = assert_fs::TempDir::new().expect("a temp dir");
        let roots = dir.child("roots.pem");
        roots.write_str(root).expect("the roots are written");
        let exe = std::env::current_exe().expect("the test binary");
        let port = peer.address().port().to_string();
        let path = roots.path().to_path_buf();
        let output = tokio::task::spawn_blocking(move || {
            Command::new(exe)
                .args([
                    "post_quantum::platform_root::platform_root_child",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, port)
                .env("SSL_CERT_FILE", path)
                .env_remove("SSL_CERT_DIR")
                .output()
        })
        .await
        .expect("the child task")
        .expect("the child runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let passed = output.status.success() && stdout.contains("1 passed");
        let completed = peer.handshake(0).is_ok_and(|seen| seen.completed);
        (passed, completed)
    }

    /// A chain whose every key is ML-DSA-65 verifies to the platform root
    /// `SSL_CERT_FILE` names, and fails when it names another ML-DSA root,
    /// so the root came from there.
    #[tokio::test]
    async fn the_platform_verifier_verifies_an_ml_dsa_chain() {
        let pki = MlDsaPki::mint().expect("the material is minted");
        assert_eq!((true, true), child_against(&pki, pki.ca()).await);
        let other = MlDsaPki::mint().expect("other material is minted");
        assert_eq!((false, false), child_against(&pki, other.ca()).await);
    }
}
