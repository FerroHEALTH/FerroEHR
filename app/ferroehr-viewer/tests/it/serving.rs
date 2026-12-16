// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer as the binary serves it: the family stack's health routes
//! answer the `healthcheck` subcommand, and the CDR and issuer clients trust
//! a private CA named by `[cdr.tls]` and `[oidc] ca_file` beside the
//! platform's roots, on every platform.

#![expect(
    clippy::expect_used,
    reason = "every step here is fixture construction: a certificate, a listener, a file; a \
              fixture that cannot be built is a broken harness, not a test outcome"
)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use ferrohealth_config::tls::TlsClientSection;
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::Registry;
use ferrohealth_server::health::Health;
use ferrohealth_server::healthcheck::Outcome;
use ferrohealth_server::section::{ServerSection, TlsSection};
use ferrohealth_session::config::oidc::OidcSection;
use rcgen::{
    BasicConstraints, CertificateParams, CertificateRevocationListParams, CrlDistributionPoint,
    ExtendedKeyUsagePurpose, IsCa, Issuer, KeyIdMethod, KeyPair, KeyUsagePurpose, SerialNumber,
};

/// A directory of its own for `name` under the test target's scratch.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("serving-{name}"));
    std::fs::create_dir_all(&dir).expect("the scratch directory");
    dir
}

/// A test CA and a certificate for `localhost` it signed, written to `dir` as
/// `ca.pem`, `server.pem` and `server.key`.
fn private_pki(dir: &Path) {
    let ca_key = KeyPair::generate().expect("a CA key");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).expect("a CA certificate");
    std::fs::write(dir.join("ca.pem"), ca.pem()).expect("the CA file");
    let issuer = Issuer::new(ca_params, ca_key);
    let key = KeyPair::generate().expect("a server key");
    let certificate = CertificateParams::new(vec!["localhost".to_owned()])
        .expect("server parameters")
        .signed_by(&key, &issuer)
        .expect("a server certificate");
    std::fs::write(dir.join("server.pem"), certificate.pem()).expect("the certificate file");
    std::fs::write(dir.join("server.key"), key.serialize_pem()).expect("the key file");
}

/// A test CA whose CRL, revoking nothing, `crl_url` serves, and a
/// certificate for `localhost` and `127.0.0.1` it signed that names that CRL,
/// written to `dir` as `ca.pem`, `server.pem` and `server.key`; the CRL, DER.
fn crl_pki(dir: &Path, crl_url: &str) -> Vec<u8> {
    let ca_key = KeyPair::generate().expect("a CA key");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca = ca_params.self_signed(&ca_key).expect("a CA certificate");
    std::fs::write(dir.join("ca.pem"), ca.pem()).expect("the CA file");
    let issuer = Issuer::new(ca_params, ca_key);
    let key = KeyPair::generate().expect("a server key");
    let mut server = CertificateParams::new(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])
        .expect("server parameters");
    server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    server.crl_distribution_points = vec![CrlDistributionPoint {
        uris: vec![crl_url.to_owned()],
    }];
    let certificate = server
        .signed_by(&key, &issuer)
        .expect("a server certificate");
    std::fs::write(dir.join("server.pem"), certificate.pem()).expect("the certificate file");
    std::fs::write(dir.join("server.key"), key.serialize_pem()).expect("the key file");
    CertificateRevocationListParams {
        this_update: rcgen::date_time_ymd(2000, 1, 1),
        next_update: rcgen::date_time_ymd(4000, 1, 1),
        crl_number: SerialNumber::from(1_u64),
        issuing_distribution_point: None,
        revoked_certs: Vec::new(),
        key_identifier_method: KeyIdMethod::Sha256,
    }
    .signed_by(&issuer)
    .expect("the CRL")
    .der()
    .to_vec()
}

/// Serves `app` on a loopback port as the binary does, over the TLS `tls`
/// names when set, with its lifecycle serving; the address.
async fn serve(app: axum::Router, tls: Option<TlsSection>, lifecycle: Lifecycle) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let address = listener.local_addr().expect("the bound address");
    let section = ServerSection {
        listen: address,
        tls,
        ..ServerSection::default()
    };
    tokio::spawn(async move {
        ferrohealth_server::serve::run(
            listener,
            app,
            &section,
            lifecycle,
            std::future::pending::<()>(),
        )
        .await
        .expect("the listener serves until the test ends");
    });
    address
}

/// The viewer's state over its default configuration, its CDR never reached.
fn app_state() -> ferroehr_viewer::state::AppState {
    let config = ferroehr_viewer::config::ViewerConfig::default();
    let cdr = ferroehr_viewer::cdr::CdrClient::new(&config.cdr)
        .expect("the default CDR client should build");
    ferroehr_viewer::state::AppState::new(config, cdr, None)
        .expect("the default session store should build")
}

/// The served viewer answers `healthcheck` healthy, and the drain withdraws
/// readiness so the same probe turns unhealthy.
#[tokio::test]
async fn the_healthcheck_asks_the_readiness_of_the_served_viewer() {
    let lifecycle = Lifecycle::default();
    let health = Health::new(Registry::default(), lifecycle.clone());
    let app = ferroehr_viewer::server::app(
        app_state(),
        health,
        ferrohealth_server::stack::StackPolicy {
            request_log: ferrohealth_telemetry::request_log::RequestLog::new(&[]),
            ..ferrohealth_server::stack::StackPolicy::default()
        },
    );
    let address = serve(app, None, lifecycle.clone()).await;
    let section = ServerSection {
        listen: address,
        ..ServerSection::default()
    };
    let mut outcome = ferroehr_viewer::cli::healthcheck(&section).await;
    for _ in 0..50 {
        if outcome == Outcome::Healthy {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        outcome = ferroehr_viewer::cli::healthcheck(&section).await;
    }
    assert_eq!(Outcome::Healthy, outcome);
    lifecycle.drain();
    assert_eq!(
        Outcome::Unhealthy(503),
        ferroehr_viewer::cli::healthcheck(&section).await
    );
}

/// A document request without a session for a path no route matches meets
/// the session guard through the family stack, as a routed page does
/// (FerroHEALTH/FerroSYS#199), and health stays open.
#[tokio::test]
async fn an_unknown_address_without_a_session_meets_the_sign_in_through_the_stack() {
    use tower::util::ServiceExt as _;
    let app = ferroehr_viewer::server::app(
        app_state(),
        Health::new(Registry::default(), Lifecycle::default()),
        ferrohealth_server::stack::StackPolicy {
            request_log: ferrohealth_telemetry::request_log::RequestLog::new(&[]),
            ..ferrohealth_server::stack::StackPolicy::default()
        },
    );
    let get = |path: &str| {
        http::Request::get(path)
            .header(http::header::ACCEPT, "text/html")
            .header(http::header::HOST, "viewer.test")
            .body(axum::body::Body::empty())
            .expect("a request")
    };
    let answer = app
        .clone()
        .oneshot(get("/no-such-screen"))
        .await
        .expect("an answer");
    assert_eq!(http::StatusCode::FOUND, answer.status());
    assert_eq!(
        Some("/sign-in?next=%2Fno-such-screen"),
        answer
            .headers()
            .get(http::header::LOCATION)
            .and_then(|value| value.to_str().ok())
    );
    let answer = app
        .oneshot(get("/health/liveness"))
        .await
        .expect("an answer");
    assert_eq!(http::StatusCode::OK, answer.status());
}

/// A CDR behind a private CA that publishes no revocation service answers
/// the client that names the CA in `[cdr.tls]
/// trust_roots_without_revocation_file`, and refuses the handshake of one
/// that does not. The stub serves `status` at the product root of the default base
/// path, where the client addresses it.
#[tokio::test]
async fn the_cdr_client_trusts_the_ca_its_tls_table_names() {
    let dir = scratch("cdr");
    private_pki(&dir);
    let status = axum::Router::new().route(
        "/ferroehr/rest/status",
        axum::routing::get(|| async { "{}" }),
    );
    let address = serve(
        status,
        Some(TlsSection::new(
            dir.join("server.pem"),
            dir.join("server.key"),
        )),
        Lifecycle::default(),
    )
    .await;
    let config = |tls: TlsClientSection| ferroehr_viewer::config::CdrConfig {
        base_url: format!("https://localhost:{}", address.port()),
        tls,
        ..ferroehr_viewer::config::CdrConfig::default()
    };

    let trusting = ferroehr_viewer::cdr::CdrClient::new(&config(TlsClientSection {
        trust_roots_without_revocation_file: Some(dir.join("ca.pem")),
        ..TlsClientSection::default()
    }))
    .expect("the client builds over the CA file");
    let url = trusting.rest_root_url("status");
    let answered = trusting
        .public(http::Method::GET, &url)
        .send()
        .await
        .expect("the CA the table names is trusted");
    assert!(answered.is(http::StatusCode::OK));

    let platform_only = ferroehr_viewer::cdr::CdrClient::new(&config(TlsClientSection::default()))
        .expect("the client builds over the platform roots");
    assert!(
        matches!(
            platform_only.public(http::Method::GET, &url).send().await,
            Err(ferroehr_viewer::error::ViewerError::CdrUnreachable(_))
        ),
        "a private CA is not among the platform's roots"
    );
}

/// Under `[cdr.tls] trust_roots_file`, every origin the CDR client calls is
/// cleared for revocation before it connects: the configured base and a
/// management surface on another host, both under a CA whose CRL a stub
/// serves.
#[tokio::test]
async fn the_cdr_client_clears_every_origin_it_calls() {
    let dir = scratch("cleared");
    let crl = std::sync::Arc::new(std::sync::OnceLock::<Vec<u8>>::new());
    let served = std::sync::Arc::clone(&crl);
    let crl_address = serve(
        axum::Router::new().route(
            "/ca.crl",
            axum::routing::get(move || {
                let der = served.get().cloned().unwrap_or_default();
                async move { der }
            }),
        ),
        None,
        Lifecycle::default(),
    )
    .await;
    crl.set(crl_pki(&dir, &format!("http://{crl_address}/ca.crl")))
        .expect("set once");
    let address = serve(
        axum::Router::new().fallback(|| async { "{}" }),
        Some(TlsSection::new(
            dir.join("server.pem"),
            dir.join("server.key"),
        )),
        Lifecycle::default(),
    )
    .await;
    let client = ferroehr_viewer::cdr::CdrClient::new(&ferroehr_viewer::config::CdrConfig {
        base_url: format!("https://localhost:{}", address.port()),
        management_base_url: format!("https://127.0.0.1:{}/management", address.port()),
        tls: TlsClientSection {
            trust_roots_file: Some(dir.join("ca.pem")),
            ..TlsClientSection::default()
        },
        ..ferroehr_viewer::config::CdrConfig::default()
    })
    .expect("the client builds over the CA file");
    for url in [
        client.rest_root_url("status"),
        client.management_url("status"),
    ] {
        let answered = client
            .public(http::Method::GET, &url)
            .send()
            .await
            .unwrap_or_else(|error| panic!("{url}: {error}"));
        assert!(answered.is(http::StatusCode::OK), "{url}");
    }
}

/// The provider client takes `[oidc.tls] trust_roots_without_revocation_file`
/// the same way: the relying party discovers a provider behind the private CA
/// it names, and not one the platform's roots alone cannot reach.
#[tokio::test]
async fn the_provider_client_trusts_the_ca_its_section_names() {
    let dir = scratch("issuer");
    private_pki(&dir);
    let issuer = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
    let metadata = std::sync::Arc::clone(&issuer);
    let discovery = axum::Router::new().route(
        "/.well-known/oauth-authorization-server",
        axum::routing::get(move || {
            let issuer = metadata.get().cloned().unwrap_or_default();
            async move {
                (
                    [(http::header::CONTENT_TYPE, "application/json")],
                    format!(
                        r#"{{"issuer":"{issuer}","authorization_endpoint":"{issuer}/authorize","token_endpoint":"{issuer}/token","jwks_uri":"{issuer}/jwks","response_types_supported":["code"]}}"#
                    ),
                )
            }
        }),
    );
    let address = serve(
        discovery,
        Some(TlsSection::new(
            dir.join("server.pem"),
            dir.join("server.key"),
        )),
        Lifecycle::default(),
    )
    .await;
    let url = format!("https://localhost:{}", address.port());
    issuer.set(url.clone()).expect("set once");
    let section = |roots: Option<PathBuf>| OidcSection {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(url.clone()),
        client_id: "ferroehr-viewer".to_owned(),
        redirect_uri: ferrohealth_secret::secret_url::SecretUrl::new(
            "http://localhost:3000/auth/callback".to_owned(),
        ),
        tls: TlsClientSection {
            trust_roots_without_revocation_file: roots,
            ..TlsClientSection::default()
        },
        ..OidcSection::default()
    };

    section(Some(dir.join("ca.pem")))
        .check_with_tls(&ferrohealth_smart::config::ServerTls)
        .expect("the section reads")
        .relying_party()
        .await
        .expect("the CA the section names is trusted");
    assert!(
        section(None)
            .check_with_tls(&ferrohealth_smart::config::ServerTls)
            .expect("the section reads")
            .relying_party()
            .await
            .is_err(),
        "a private CA is not among the platform's roots"
    );
}

/// A trust roots file that does not read, or holds no certificate, refuses
/// the CDR client, naming the key, and a provider roots file that does not
/// read refuses `[oidc]`, naming its key.
#[test]
fn an_unreadable_or_empty_roots_file_refuses_the_client() {
    let dir = scratch("refused");
    std::fs::write(dir.join("empty.pem"), "").expect("the empty file");
    for path in [dir.join("absent.pem"), dir.join("empty.pem")] {
        let refused = ferroehr_viewer::cdr::CdrClient::new(&ferroehr_viewer::config::CdrConfig {
            tls: TlsClientSection {
                trust_roots_file: Some(path.clone()),
                ..TlsClientSection::default()
            },
            ..ferroehr_viewer::config::CdrConfig::default()
        });
        let Err(error) = refused else {
            panic!("{} must refuse the CDR client", path.display());
        };
        let chain = ferroehr_viewer::error::error_chain(&error);
        assert!(chain.contains("cdr.tls.trust_roots_file"), "{chain}");
    }
    let refused = OidcSection {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(
            "https://idp.example.org".to_owned(),
        ),
        client_id: "ferroehr-viewer".to_owned(),
        redirect_uri: ferrohealth_secret::secret_url::SecretUrl::new(
            "http://localhost:3000/auth/callback".to_owned(),
        ),
        tls: TlsClientSection {
            trust_roots_file: Some(dir.join("absent.pem")),
            ..TlsClientSection::default()
        },
        ..OidcSection::default()
    }
    .check_with_tls(&ferrohealth_smart::config::ServerTls);
    let Err(error) = refused else {
        panic!("an absent oidc.tls.trust_roots_file must refuse the section");
    };
    let chain = ferroehr_viewer::error::error_chain(&error);
    assert!(chain.contains("oidc.tls"), "{chain}");
}
