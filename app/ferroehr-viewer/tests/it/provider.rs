// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A test OpenID Provider of the suite's own.
//!
//! `ferrohealth-smart`'s relying party exchanges a code for the access token
//! a test names and an ID Token this provider signs with ES256 under a key
//! made for the run (OpenID Connect Core 1.0 §3.1.3), so the session a test
//! begins holds what a real sign-in leaves. No specification governs the
//! harness: our own design.

use std::error::Error;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_session::config::oidc::OidcSection;
use jsonwebtoken::jwk::{Jwk, JwkSet, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Serialize;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The viewer's client id at the test provider.
pub(crate) const CLIENT_ID: &str = "ferroehr-viewer";

/// The path the provider publishes its key set at.
const JWKS_PATH: &str = "/jwks.json";

/// The claims of an ID Token the provider signs.
#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    aud: &'a str,
    sub: &'a str,
    iat: i64,
    exp: i64,
    nonce: &'a str,
    name: &'a str,
}

/// The token answer of a code grant (RFC 6749 §5.1, OpenID Connect Core 1.0
/// §3.1.3.3).
#[derive(Serialize)]
struct Grant<'a> {
    access_token: &'a str,
    token_type: &'a str,
    id_token: &'a str,
    refresh_token: &'a str,
}

/// A test OpenID Provider: its server, publishing its key set, and the key
/// that signs its ID Tokens.
pub(crate) struct Provider {
    server: MockServer,
    key: EncodingKey,
}

impl Provider {
    /// Starts a provider on a free loopback port with a key made for the run.
    pub(crate) async fn start() -> Result<Self, Box<dyn Error>> {
        let server = MockServer::start().await;
        let pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_unspecified| "a P-256 key pair")?;
        let key = EncodingKey::from_ec_der(pkcs8.as_ref());
        let mut jwk = Jwk::from_encoding_key(&key, Algorithm::ES256)?;
        jwk.common.key_id = Some(String::from("k1"));
        jwk.common.public_key_use = Some(PublicKeyUse::Signature);
        jwk.common.key_algorithm = Some(KeyAlgorithm::ES256);
        Mock::given(method("GET"))
            .and(path(JWKS_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                serde_json::to_string(&JwkSet { keys: vec![jwk] })?,
                "application/json",
            ))
            .mount(&server)
            .await;
        Ok(Self { server, key })
    }

    /// The provider's issuer identifier, its base URL.
    pub(crate) fn uri(&self) -> String {
        self.server.uri()
    }

    /// The viewer's `[oidc]` section at this provider, with every endpoint
    /// named.
    pub(crate) fn section(&self) -> OidcSection {
        let uri = self.uri();
        OidcSection {
            issuer: SecretUrl::new(uri.clone()),
            authorization_endpoint: Some(SecretUrl::new(format!("{uri}/auth"))),
            token_endpoint: Some(SecretUrl::new(format!("{uri}/token"))),
            jwks_uri: Some(SecretUrl::new(format!("{uri}{JWKS_PATH}"))),
            end_session_endpoint: Some(SecretUrl::new(format!("{uri}/logout"))),
            post_logout_redirect_uri: Some(SecretUrl::new("http://127.0.0.1:3000/signed-out")),
            client_id: String::from(CLIENT_ID),
            redirect_uri: SecretUrl::new("http://127.0.0.1:3000/auth/callback"),
            ..OidcSection::default()
        }
    }

    /// Serves the provider's OpenID Provider metadata, offering
    /// `private_key_jwt` signed with ES384, which a client that holds a key
    /// reads at start (RFC 8414 §2).
    pub(crate) async fn serve_discovery(&self) -> Result<(), Box<dyn Error>> {
        #[derive(Serialize)]
        struct Metadata {
            issuer: String,
            authorization_endpoint: String,
            token_endpoint: String,
            jwks_uri: String,
            response_types_supported: [&'static str; 1],
            subject_types_supported: [&'static str; 1],
            id_token_signing_alg_values_supported: [&'static str; 1],
            token_endpoint_auth_methods_supported: [&'static str; 1],
            token_endpoint_auth_signing_alg_values_supported: [&'static str; 1],
        }
        let uri = self.uri();
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                serde_json::to_string(&Metadata {
                    issuer: uri.clone(),
                    authorization_endpoint: format!("{uri}/auth"),
                    token_endpoint: format!("{uri}/token"),
                    jwks_uri: format!("{uri}{JWKS_PATH}"),
                    response_types_supported: ["code"],
                    subject_types_supported: ["public"],
                    id_token_signing_alg_values_supported: ["ES256"],
                    token_endpoint_auth_methods_supported: ["private_key_jwt"],
                    token_endpoint_auth_signing_alg_values_supported: ["ES384"],
                })?,
                "application/json",
            ))
            .mount(&self.server)
            .await;
        Ok(())
    }

    /// Serves FerroSMART's EHR launch API: the discovery document naming
    /// `{issuer}/launch`, and that endpoint answering `status` with `body`
    /// to a post whose form carries every one of `carried`.
    pub(crate) async fn serve_launch(
        &self,
        carried: &[&str],
        status: u16,
        body: &str,
    ) -> Result<(), Box<dyn Error>> {
        #[derive(Serialize)]
        struct Discovery {
            launch_registration_endpoint: String,
        }
        Mock::given(method("GET"))
            .and(path("/.well-known/smart-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                serde_json::to_string(&Discovery {
                    launch_registration_endpoint: format!("{}/launch", self.uri()),
                })?,
                "application/json",
            ))
            .mount(&self.server)
            .await;
        let mut post = Mock::given(method("POST")).and(path("/launch"));
        for pair in carried {
            post = post.and(body_string_contains(*pair));
        }
        post.respond_with(ResponseTemplate::new(status).set_body_raw(body, "application/json"))
            .expect(1)
            .mount(&self.server)
            .await;
        Ok(())
    }

    /// The forms the viewer posted to the launch API, each as its text.
    pub(crate) async fn launch_posts(&self) -> Vec<String> {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.url.path() == "/launch")
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect()
    }

    /// Answers the next code grant with `access` and `refresh`, and an ID
    /// Token that carries `nonce`, the one the viewer's authorization
    /// request sent.
    pub(crate) async fn answer_grant(
        &self,
        nonce: &str,
        access: &str,
        refresh: &str,
    ) -> Result<(), Box<dyn Error>> {
        let now = jiff::Timestamp::now().as_second();
        let issuer = self.uri();
        let claims = Claims {
            iss: &issuer,
            aud: CLIENT_ID,
            sub: "synthetic-user",
            iat: now,
            exp: now + 300,
            nonce,
            name: "Synthetic User",
        };
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(String::from("k1"));
        let id_token = jsonwebtoken::encode(&header, &claims, &self.key)?;
        let grant = Grant {
            access_token: access,
            token_type: "Bearer",
            id_token: &id_token,
            refresh_token: refresh,
        };
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(serde_json::to_string(&grant)?, "application/json"),
            )
            .mount(&self.server)
            .await;
        Ok(())
    }
}
