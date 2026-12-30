// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![allow(
    clippy::panic_in_result_fn,
    clippy::panic,
    reason = "test assertions/diagnostics/fixtures: Result-returning tests assert and name \
              the unexpected outcome (.claude/rules/testing.md §Test shapes); `allow`, not \
              `expect`, because #[tokio::test] moves each body into an async block, which \
              these lints do not reach uniformly"
)]
//! Contract tests for the client runtime beneath the generated clients: the
//! raw passthrough (`Client::forward`), the credentials provider asked per
//! attempt, and per-call options (a deadline, extra headers).
//!
//! No openEHR spec governs these mechanisms; the general statuses they leave
//! unclassified (`401`, `403`, `5xx`) are the ITS-REST docs text
//! (`docs/specs/openehr/ITS-REST/specifications/docs/overview/Requests_and_responses.md`
//! §HTTP status codes). Every mock carries `.expect(n)`, verified when the
//! server drops.

use std::error::Error;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use http::{HeaderValue, Method, StatusCode};
use openehr_its::rest::client::{
    CallOptions, Client, ClientError, Credentials, CredentialsError, CredentialsProvider,
    DpopProofRequest, DpopProver, InvalidCredentials, Request, ReqwestTransport, RetryPolicy,
    Transport, TransportError,
};
use openehr_its::rest::generated::ehr;
use stub_server::MockServer;
use wiremock::matchers::{body_bytes, header, method, path};
use wiremock::{Mock, ResponseTemplate};

/// A test's plumbing error: every fallible step propagates with `?`.
type TestResult = Result<(), Box<dyn Error>>;

/// The EHR id every request names.
const EHR_ID: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

/// A client for the mock server's root, over the `reqwest` engine.
fn client_for(server: &MockServer) -> Result<Client<ReqwestTransport>, Box<dyn Error>> {
    let transport = ReqwestTransport::with_timeout(Duration::from_secs(10))?;
    Ok(Client::new(transport, server.uri().parse()?)?)
}

/// `ehr_get_by_id` parameters for the fixture EHR with `accept`.
fn get_ehr(accept: Option<&str>) -> ehr::EhrGetByIdParams {
    ehr::EhrGetByIdParams {
        ehr_id: EHR_ID.to_owned(),
        accept: accept.map(str::to_owned),
    }
}

// ── raw passthrough ─────────────────────────────────────────────────────────

/// A forwarded request reaches the service byte for byte (body, query,
/// headers), and the answer comes back with its status, `Location`, `ETag`
/// and body bytes untouched.
#[tokio::test]
async fn forward_passes_bytes_through_unchanged() -> TestResult {
    let server = MockServer::start().await;
    let sent = b"{ \"_type\":\"COMPOSITION\",  \"name\" : {\"value\":\"x\"}\n}".to_vec();
    let answered = b"{\"uid\" :  \"8849182c::cdr.example.org::1\"}".to_vec();
    let location = format!(
        "https://upstream.example.org/openehr/v1/ehr/{EHR_ID}/composition/8849182c::cdr.example.org::1"
    );
    Mock::given(method("POST"))
        .and(path(format!("/ehr/{EHR_ID}/composition")))
        .and(body_bytes(sent.clone()))
        .and(header("content-type", "application/json"))
        .and(header("prefer", "return=identifier"))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("Location", location.as_str())
                .insert_header("ETag", "\"8849182c::cdr.example.org::1\"")
                .set_body_raw(answered.clone(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = client_for(&server)?;
    let mut request = Request::new(Method::POST, format!("/ehr/{EHR_ID}/composition"));
    request.raw_query("templateId=Vital%20Signs&x");
    request
        .headers_mut()
        .insert("prefer", HeaderValue::from_static("return=identifier"));
    request.raw_body(sent, Some(HeaderValue::from_static("application/json")));
    let answer = client.forward(&request, false).await?;
    assert_eq!(answer.status(), StatusCode::CREATED);
    assert_eq!(answer.header("Location"), Some(location));
    assert_eq!(
        answer.header("ETag").as_deref(),
        Some("\"8849182c::cdr.example.org::1\"")
    );
    assert_eq!(answer.body(), answered.as_slice());
    let received = server
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    let query = received
        .first()
        .and_then(|r| r.url.query().map(str::to_owned));
    assert_eq!(query.as_deref(), Some("templateId=Vital%20Signs&x"));
    Ok(())
}

/// A `500` and a `401` come back as answers from `forward`, sent once each:
/// nothing is classified and nothing is retried.
#[tokio::test]
async fn forward_returns_every_status_as_an_answer() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .respond_with(ResponseTemplate::new(500).set_body_raw("upstream down", "text/plain"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ehr"))
        .respond_with(
            ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Bearer realm=\"cdr\""),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = client_for(&server)?.with_retry(RetryPolicy {
        max_attempts: 5,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(1),
    });
    let failed = client
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await?;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(failed.into_body(), b"upstream down".as_slice());
    let refused = client
        .forward(&Request::new(Method::GET, "/ehr".to_owned()), false)
        .await?;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        refused.header("WWW-Authenticate").as_deref(),
        Some("Bearer realm=\"cdr\"")
    );
    Ok(())
}

/// Every public `ReqwestTransport` constructor, built with defaults.
fn every_transport() -> Result<Vec<(&'static str, ReqwestTransport)>, Box<dyn Error>> {
    Ok(vec![
        ("new", ReqwestTransport::new(reqwest::Client::builder())?),
        (
            "with_builder_timeout",
            ReqwestTransport::with_builder_timeout(
                reqwest::Client::builder(),
                Duration::from_secs(10),
            )?,
        ),
        (
            "with_timeout",
            ReqwestTransport::with_timeout(Duration::from_secs(10))?,
        ),
    ])
}

/// A `303` and a `307` come back from `forward` as received, over every
/// transport constructor, and the `Location` they name is never requested:
/// a followed redirect would re-send the request, credentials and all, to a
/// host the caller did not name.
#[tokio::test]
async fn forward_returns_a_redirect_as_received_over_every_constructor() -> TestResult {
    let elsewhere = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&elsewhere)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&elsewhere)
        .await;
    let target = format!("{}/ehr/{EHR_ID}", elsewhere.uri());
    for (name, transport) in every_transport()? {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/ehr/{EHR_ID}")))
            .respond_with(ResponseTemplate::new(303).insert_header("Location", target.as_str()))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/ehr"))
            .respond_with(ResponseTemplate::new(307).insert_header("Location", target.as_str()))
            .expect(1)
            .mount(&server)
            .await;
        let client = Client::new(transport, server.uri().parse()?)?
            .with_credentials(Credentials::bearer("onward-token".to_owned()));
        let seen = client
            .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
            .await?;
        assert_eq!(seen.status(), StatusCode::SEE_OTHER, "{name}");
        assert_eq!(
            seen.header("Location").as_deref(),
            Some(target.as_str()),
            "{name}"
        );
        let mut post = Request::new(Method::POST, "/ehr".to_owned());
        post.raw_body(
            b"{}".to_vec(),
            Some(HeaderValue::from_static("application/json")),
        );
        let seen = client.forward(&post, false).await?;
        assert_eq!(seen.status(), StatusCode::TEMPORARY_REDIRECT, "{name}");
        assert_eq!(
            seen.header("Location").as_deref(),
            Some(target.as_str()),
            "{name}"
        );
    }
    let followed = elsewhere
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    assert!(followed.is_empty(), "a redirect was followed: {followed:?}");
    Ok(())
}

/// A credential that breaks RFC 7617 §2 fails the call before anything is
/// sent, and the cause downcasts to the crate's own `InvalidCredentials`.
#[tokio::test]
async fn invalid_credentials_fail_before_sending() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = client_for(&server)?.with_credentials(Credentials::basic("al:ice", "pw"));
    let failed = client
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await;
    match failed {
        Err(error @ ClientError::InvalidCredentials { .. }) => {
            let cause = error
                .source()
                .and_then(|source| source.downcast_ref::<InvalidCredentials>());
            assert!(
                matches!(cause, Some(InvalidCredentials::ColonInUserId)),
                "{cause:?}"
            );
        }
        other => panic!("expected InvalidCredentials, got {other:?}"),
    }
    Ok(())
}

// ── credentials provider ────────────────────────────────────────────────────

/// A provider that hands out `t1`, `t2`, … and counts what it was told.
#[derive(Debug, Default)]
struct RotatingTokens {
    asked: AtomicUsize,
    refused: AtomicUsize,
}

#[async_trait::async_trait]
impl CredentialsProvider for RotatingTokens {
    async fn credentials(&self) -> Result<Credentials, CredentialsError> {
        let n = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(Credentials::bearer(format!("t{n}")))
    }

    fn refused(&self) {
        self.refused.fetch_add(1, Ordering::SeqCst);
    }
}

/// The provider is asked once per attempt, so the retry after a failure
/// carries the next token.
#[tokio::test]
async fn the_provider_is_asked_per_attempt_and_a_retry_sends_the_new_token() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("authorization", "Bearer t1"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("authorization", "Bearer t2"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let provider = std::sync::Arc::new(RotatingTokens::default());
    let client = client_for(&server)?
        .with_retry(RetryPolicy {
            max_attempts: 3,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(5),
        })
        .with_credentials_provider(std::sync::Arc::clone(&provider));
    let outcome = ehr::client::EhrClient::new(&client)
        .ehr_get_by_id(&get_ehr(None))
        .await?;
    assert!(matches!(
        outcome,
        ehr::client::EhrGetByIdOutcome::NotFound { .. }
    ));
    assert_eq!(provider.asked.load(Ordering::SeqCst), 2);
    assert_eq!(provider.refused.load(Ordering::SeqCst), 0);
    Ok(())
}

/// A `401` tells the provider its credential was refused, and the next
/// request carries the token it rotated to.
#[tokio::test]
async fn a_401_reports_the_refusal_and_the_next_request_rotates() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("authorization", "Bearer t1"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("authorization", "Bearer t2"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let provider = std::sync::Arc::new(RotatingTokens::default());
    let client = client_for(&server)?.with_credentials_provider(std::sync::Arc::clone(&provider));
    let refused = ehr::client::EhrClient::new(&client)
        .ehr_get_by_id(&get_ehr(None))
        .await;
    assert!(matches!(refused, Err(ClientError::Unauthorized { .. })));
    assert_eq!(provider.refused.load(Ordering::SeqCst), 1);
    let outcome = ehr::client::EhrClient::new(&client)
        .ehr_get_by_id(&get_ehr(None))
        .await?;
    assert!(matches!(
        outcome,
        ehr::client::EhrGetByIdOutcome::NotFound { .. }
    ));
    Ok(())
}

/// The token endpoint a provider could not reach.
#[derive(Debug, thiserror::Error)]
#[error("the token endpoint answered 503")]
struct TokenEndpointDown;

/// A provider that never obtains a token.
#[derive(Debug)]
struct Unreachable;

#[async_trait::async_trait]
impl CredentialsProvider for Unreachable {
    async fn credentials(&self) -> Result<Credentials, CredentialsError> {
        Err(CredentialsError::new(TokenEndpointDown))
    }
}

/// A provider failure is a typed error carrying the provider's own error as
/// its cause, and nothing is sent.
#[tokio::test]
async fn a_provider_failure_carries_its_cause_and_sends_nothing() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = client_for(&server)?.with_credentials_provider(Unreachable);
    let Err(error) = ehr::client::EhrClient::new(&client)
        .ehr_get_by_id(&get_ehr(None))
        .await
    else {
        panic!("a provider failure must fail the call");
    };
    assert!(
        matches!(error, ClientError::Credentials { .. }),
        "{error:?}"
    );
    let provider_error = error
        .source()
        .ok_or("the error names its provider failure")?;
    assert!(provider_error.downcast_ref::<CredentialsError>().is_some());
    let cause = provider_error
        .source()
        .ok_or("the provider failure names its cause")?;
    assert!(
        cause.downcast_ref::<TokenEndpointDown>().is_some(),
        "the cause downcasts to the provider's own error type: {cause:?}"
    );
    Ok(())
}

/// A client's `Debug` never prints the secret of its static credentials.
#[test]
fn client_debug_redacts_static_credentials() -> TestResult {
    // A secret drawn per run, so no fixed string can satisfy the assertion.
    let secret = format!(
        "secret-{:016x}",
        BuildHasher::hash_one(&RandomState::new(), "client-debug")
    );
    let transport = ReqwestTransport::with_timeout(Duration::from_secs(1))?;
    let client = Client::new(transport, "https://cdr.example.org/openehr/v1".parse()?)?
        .with_credentials(Credentials::basic("alice", secret.as_str()));
    let printed = format!("{client:?}");
    assert!(!printed.contains(&secret), "{printed}");
    assert!(printed.contains("alice"));
    Ok(())
}

// ── per-call options ────────────────────────────────────────────────────────

/// An option header reaches the service on a generated method, replacing a
/// same-named header the method would send.
#[tokio::test]
async fn option_headers_reach_the_service_and_replace_generated_ones() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("x-request-id", "req-42"))
        .and(header("accept", "application/json"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let client = client_for(&server)?;
    let options = CallOptions::default()
        .with_header("x-request-id", "req-42")?
        .with_header("Accept", "application/json")?;
    let outcome = ehr::client::EhrClient::new(&client)
        .with_options(options)
        .ehr_get_by_id(&get_ehr(Some("application/xml")))
        .await?;
    assert!(matches!(
        outcome,
        ehr::client::EhrGetByIdOutcome::NotFound { .. }
    ));
    let received = server
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    let accepts: Vec<_> = received
        .first()
        .map_or_default(|r| r.headers.get_all("accept").iter().cloned().collect());
    assert_eq!(accepts, [HeaderValue::from_static("application/json")]);
    Ok(())
}

/// A deadline shorter than the service's answer ends the call with the
/// engine's timeout, well before the answer would have arrived.
#[tokio::test]
async fn a_deadline_shorter_than_the_answer_times_out() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ehr"))
        .respond_with(ResponseTemplate::new(204).set_delay(Duration::from_secs(3)))
        .expect(1)
        .mount(&server)
        .await;
    let client = client_for(&server)?;
    let params = ehr::EhrCreateParams {
        prefer: None,
        accept: None,
        content_type: None,
        openehr_version: None,
        openehr_audit_details: None,
    };
    let started = Instant::now();
    let result = ehr::client::EhrClient::new(&client)
        .with_options(CallOptions::default().with_timeout(Duration::from_millis(200)))
        .ehr_create(&params, None)
        .await;
    assert!(
        matches!(
            result,
            Err(ClientError::Transport {
                source: TransportError::Timeout { .. },
                ..
            })
        ),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    Ok(())
}

/// A deadline already passed fails the call before anything is sent.
#[tokio::test]
async fn an_elapsed_deadline_fails_before_sending() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = client_for(&server)?;
    let result = ehr::client::EhrClient::new(&client)
        .with_options(CallOptions::default().with_deadline(Instant::now()))
        .ehr_get_by_id(&get_ehr(None))
        .await;
    assert!(
        matches!(
            result,
            Err(ClientError::DeadlineElapsed { sent: false, .. })
        ),
        "{result:?}"
    );
    let mut request = Request::new(Method::GET, format!("/ehr/{EHR_ID}"));
    request.set_deadline(Instant::now());
    assert!(matches!(
        client.forward(&request, false).await,
        Err(ClientError::DeadlineElapsed { sent: false, .. })
    ));
    Ok(())
}

/// Retries stop at the deadline: a backoff that would end after it is not
/// waited out, and the last failure is returned.
#[tokio::test]
async fn retries_stop_at_the_deadline() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .respond_with(ResponseTemplate::new(503))
        .expect(2..=6)
        .mount(&server)
        .await;
    let client = client_for(&server)?.with_retry(RetryPolicy {
        max_attempts: 20,
        initial_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_millis(100),
    });
    let started = Instant::now();
    let result = ehr::client::EhrClient::new(&client)
        .with_options(CallOptions::default().with_timeout(Duration::from_millis(450)))
        .ehr_get_by_id(&get_ehr(None))
        .await;
    assert!(
        matches!(
            result,
            Err(ClientError::ServiceFailure {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            })
        ),
        "{result:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "twenty attempts would take two seconds"
    );
    Ok(())
}

/// A request deadline only ever shrinks: options apply the earlier of their
/// deadline and the one already set.
#[test]
fn a_request_deadline_only_shrinks() {
    let soon = Instant::now();
    let later = soon + Duration::from_secs(60);
    let mut request = Request::new(Method::GET, "/ehr".to_owned());
    request.set_deadline(soon);
    request.apply_options(&CallOptions::default().with_deadline(later));
    assert_eq!(request.deadline(), Some(soon));
}

/// An `Authorization` option header is marked sensitive, so `Debug` hides it.
#[test]
fn an_authorization_option_is_hidden_from_debug() -> TestResult {
    let options = CallOptions::default().with_header("Authorization", "Bearer secret-token")?;
    assert!(!format!("{options:?}").contains("secret-token"));
    Ok(())
}

// ── DPoP (RFC 9449) ─────────────────────────────────────────────────────────

/// A prover that signs nothing: its proof names the method, the URI and the
/// nonce it was last given, so a mock can match on what it saw. The nonce is
/// tagged so the proof never ends in a space, which the receiving server trims.
#[derive(Debug, Default)]
struct EchoProver {
    nonce: std::sync::Mutex<Option<String>>,
    proofs: AtomicUsize,
}

#[async_trait::async_trait]
impl DpopProver for EchoProver {
    async fn proof(&self, request: &DpopProofRequest<'_>) -> Result<String, CredentialsError> {
        use secrecy::ExposeSecret as _;
        self.proofs.fetch_add(1, Ordering::SeqCst);
        let nonce = self
            .nonce
            .lock()
            .map_err(|poisoned| CredentialsError::new(poisoned.to_string()))?
            .clone()
            .unwrap_or_default();
        Ok(format!(
            "{} {} {} nonce={nonce}",
            request.method(),
            request.uri(),
            request.access_token().expose_secret()
        ))
    }

    fn nonce(&self, nonce: &str) {
        if let Ok(mut held) = self.nonce.lock() {
            *held = Some(nonce.to_owned());
        }
    }
}

/// A `Credentials::Dpop` is sent under the `DPoP` scheme (RFC 9449 §7.1), and the
/// prover signs over the final method and URL, query included.
#[tokio::test]
async fn a_dpop_credential_sends_the_dpop_scheme_and_a_proof_over_the_final_url() -> TestResult {
    let server = MockServer::start().await;
    let url = format!("{}/ehr/{EHR_ID}?version_at_time=now", server.uri());
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .and(header("authorization", "DPoP tok"))
        .and(header("dpop", format!("GET {url} tok nonce=").as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(EchoProver::default());
    let client = client_for(&server)?
        .with_credentials(Credentials::dpop("tok"))
        .with_dpop_prover(std::sync::Arc::clone(&prover));
    let mut request = Request::new(Method::GET, format!("/ehr/{EHR_ID}"));
    request.query("version_at_time", "now");
    let answer = client.forward(&request, false).await?;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    assert_eq!(prover.proofs.load(Ordering::SeqCst), 1);
    Ok(())
}

/// A `401` `use_dpop_nonce` challenge (RFC 9449 §9) is answered with exactly
/// one re-send whose proof carries the supplied nonce.
#[tokio::test]
async fn a_dpop_nonce_challenge_is_answered_with_one_resend() -> TestResult {
    let server = MockServer::start().await;
    let url = format!("{}/ehr/{EHR_ID}", server.uri());
    Mock::given(method("GET"))
        .and(header("dpop", format!("GET {url} tok nonce=").as_str()))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("www-authenticate", r#"DPoP error="use_dpop_nonce""#)
                .insert_header("dpop-nonce", "n1"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("dpop", format!("GET {url} tok nonce=n1").as_str()))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(EchoProver::default());
    let client = client_for(&server)?
        .with_credentials(Credentials::dpop("tok"))
        .with_dpop_prover(std::sync::Arc::clone(&prover));
    let outcome = ehr::client::EhrClient::new(&client)
        .ehr_get_by_id(&get_ehr(None))
        .await?;
    assert!(matches!(
        outcome,
        ehr::client::EhrGetByIdOutcome::NotFound { .. }
    ));
    assert_eq!(prover.proofs.load(Ordering::SeqCst), 2);
    Ok(())
}

/// A prover whose second proof outlasts the call's deadline.
#[derive(Debug, Default)]
struct SlowResendProver {
    proofs: AtomicUsize,
}

#[async_trait::async_trait]
impl DpopProver for SlowResendProver {
    async fn proof(&self, _request: &DpopProofRequest<'_>) -> Result<String, CredentialsError> {
        if self.proofs.fetch_add(1, Ordering::SeqCst) > 0 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        Ok("proof".to_owned())
    }

    fn nonce(&self, _nonce: &str) {}
}

/// A deadline that passes before the nonce re-send reports that the first
/// send went out, unlike one that passed before any send.
#[tokio::test]
async fn a_deadline_passed_before_the_nonce_resend_reports_a_sent_request() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("www-authenticate", r#"DPoP error="use_dpop_nonce""#)
                .insert_header("dpop-nonce", "n1"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(SlowResendProver::default());
    let client = client_for(&server)?
        .with_credentials(Credentials::dpop("tok"))
        .with_dpop_prover(std::sync::Arc::clone(&prover));
    let mut request = Request::new(Method::GET, format!("/ehr/{EHR_ID}"));
    request.set_deadline(Instant::now() + Duration::from_millis(200));
    let result = client.forward(&request, false).await;
    assert!(
        matches!(result, Err(ClientError::DeadlineElapsed { sent: true, .. })),
        "{result:?}"
    );
    assert_eq!(prover.proofs.load(Ordering::SeqCst), 2);
    Ok(())
}

/// A prover that fails from its `fail_from`-th proof on (counting from zero).
#[derive(Debug)]
struct FailingProver {
    fail_from: usize,
    proofs: AtomicUsize,
}

#[async_trait::async_trait]
impl DpopProver for FailingProver {
    async fn proof(&self, _request: &DpopProofRequest<'_>) -> Result<String, CredentialsError> {
        if self.proofs.fetch_add(1, Ordering::SeqCst) >= self.fail_from {
            return Err(CredentialsError::new("the signing key is unavailable"));
        }
        Ok("proof".to_owned())
    }

    fn nonce(&self, _nonce: &str) {}
}

/// A client whose prover fails from its `fail_from`-th proof on, against a
/// service that answers every request with a `use_dpop_nonce` challenge.
async fn failing_prover_call(
    fail_from: usize,
) -> Result<(MockServer, ClientError), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("www-authenticate", r#"DPoP error="use_dpop_nonce""#)
                .insert_header("dpop-nonce", "n1"),
        )
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(FailingProver {
        fail_from,
        proofs: AtomicUsize::new(0),
    });
    let client = client_for(&server)?
        .with_credentials(Credentials::dpop("tok"))
        .with_dpop_prover(prover);
    let error = client
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await
        .err()
        .ok_or("the call should fail on the proof")?;
    Ok((server, error))
}

/// A proof that fails on the first attempt reports that nothing was sent.
#[tokio::test]
async fn a_first_proof_failure_reports_nothing_sent() -> TestResult {
    let (server, error) = failing_prover_call(0).await?;
    assert!(
        matches!(error, ClientError::DpopProof { sent: false, .. }),
        "{error:?}"
    );
    let received = server
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    assert!(received.is_empty());
    Ok(())
}

/// A proof that fails on the nonce re-send reports that the first send went
/// out.
#[tokio::test]
async fn a_resend_proof_failure_reports_a_sent_request() -> TestResult {
    let (server, error) = failing_prover_call(1).await?;
    assert!(
        matches!(error, ClientError::DpopProof { sent: true, .. }),
        "{error:?}"
    );
    let received = server
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    assert_eq!(received.len(), 1);
    Ok(())
}

/// A second `use_dpop_nonce` challenge is not answered again: the caller sees
/// the `401`.
#[tokio::test]
async fn a_repeated_dpop_nonce_challenge_is_returned() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("www-authenticate", r#"DPoP error="use_dpop_nonce""#)
                .insert_header("dpop-nonce", "again"),
        )
        .expect(2)
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(EchoProver::default());
    let client = client_for(&server)?
        .with_credentials(Credentials::dpop("tok"))
        .with_dpop_prover(std::sync::Arc::clone(&prover));
    let answer = client
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await?;
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(prover.proofs.load(Ordering::SeqCst), 2);
    Ok(())
}

/// Under Bearer credentials the prover is never asked and no `DPoP` header is
/// sent.
#[tokio::test]
async fn a_bearer_credential_never_asks_the_prover() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let prover = std::sync::Arc::new(EchoProver::default());
    let client = client_for(&server)?
        .with_credentials(Credentials::bearer("tok"))
        .with_dpop_prover(std::sync::Arc::clone(&prover));
    let answer = client
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await?;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let received = server
        .received_requests()
        .await
        .ok_or("request recording is off")?;
    assert!(received.iter().all(|r| !r.headers.contains_key("dpop")));
    assert_eq!(prover.proofs.load(Ordering::SeqCst), 0);
    Ok(())
}

// ── answer body limit ───────────────────────────────────────────────────────

/// A client whose engine reads at most `limit` body bytes of one answer.
fn limited_client(base: &str, limit: usize) -> Result<Client<ReqwestTransport>, Box<dyn Error>> {
    let transport = ReqwestTransport::with_timeout(Duration::from_secs(10))?.with_max_body(limit);
    Ok(Client::new(transport, base.parse()?)?)
}

/// An answer whose declared length is past the limit fails with its status
/// and the limit, is not retried, and a body exactly at the limit is read whole.
#[tokio::test]
async fn a_declared_body_past_the_limit_is_refused_with_its_status() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .respond_with(ResponseTemplate::new(400).set_body_raw(vec![b'x'; 17], "text/plain"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![b'y'; 16], "text/plain"))
        .expect(1)
        .mount(&server)
        .await;
    let client = limited_client(&server.uri(), 16)?.with_retry(RetryPolicy {
        max_attempts: 5,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(1),
    });
    let result = client
        .execute(Request::new(Method::GET, format!("/ehr/{EHR_ID}")))
        .await;
    match result {
        Err(ref refused @ ClientError::AnswerTooLarge { status, limit, .. }) => {
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(limit, 16);
            assert!(!refused.is_retryable());
        }
        other => panic!("expected AnswerTooLarge, got {other:?}"),
    }
    let whole = client
        .execute(Request::new(Method::GET, "/ehr".to_owned()))
        .await?;
    assert_eq!(whole.body(), [b'y'; 16].as_slice());
    Ok(())
}

/// A `HEAD` answer declares the length of the representation but carries no
/// body (RFC 9110 §9.3.2), so a declared length past the limit is no refusal.
#[tokio::test]
async fn a_head_answer_is_not_measured_by_its_declared_length() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("HEAD"))
        .and(path(format!("/ehr/{EHR_ID}")))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![b'x'; 64], "text/plain"))
        .expect(1)
        .mount(&server)
        .await;
    let client = limited_client(&server.uri(), 16)?;
    let answer = client
        .forward(&Request::new(Method::HEAD, format!("/ehr/{EHR_ID}")), false)
        .await?;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.body(), b"");
    Ok(())
}

/// Starts a server that answers every request `200` with a chunked body of
/// `chunks` 1 KiB chunks, or an endless one under `None`, and returns its base
/// URL.
async fn chunked_server(chunks: Option<usize>) -> Result<String, Box<dyn Error>> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0_u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(buf.get(..n).unwrap_or_default()),
                    }
                }
                let start = b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\n\
                              transfer-encoding: chunked\r\n\r\n";
                if socket.write_all(start).await.is_err() {
                    return;
                }
                let chunk = format!("400\r\n{}\r\n", "z".repeat(1024));
                let mut sent = 0;
                while chunks.is_none_or(|chunks| sent < chunks) {
                    if socket.write_all(chunk.as_bytes()).await.is_err() {
                        return;
                    }
                    sent += 1;
                }
                let _end = socket.write_all(b"0\r\n\r\n").await;
            });
        }
    });
    Ok(base)
}

/// An endless chunked body is cut off once it passes the limit and fails
/// with its status; a chunked body inside the limit is read whole.
#[tokio::test]
async fn a_chunked_body_is_cut_off_at_the_limit() -> TestResult {
    let endless = chunked_server(None).await?;
    let started = Instant::now();
    let result = limited_client(&endless, 4096)?
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await;
    assert!(
        matches!(
            result,
            Err(ClientError::AnswerTooLarge {
                status: StatusCode::OK,
                limit: 4096,
                ..
            })
        ),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let bounded = chunked_server(Some(4)).await?;
    let answer = limited_client(&bounded, 4096)?
        .forward(&Request::new(Method::GET, format!("/ehr/{EHR_ID}")), false)
        .await?;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.body(), "z".repeat(4096).as_bytes());
    Ok(())
}

/// The invented subject the requests below name in their address.
const SUBJECT_IN_ADDRESS: &str = "SUBJECT-IN-ADDRESS-7";

/// Sends a `GET /ehr` for [`SUBJECT_IN_ADDRESS`] to `base` over `engine` and
/// asserts that the failure holds neither the subject nor the address in its
/// text, its causes or its `Debug`.
async fn failure_without_its_address(
    engine: &ReqwestTransport,
    base: &str,
) -> Result<TransportError, Box<dyn Error>> {
    let request = http::Request::get(format!(
        "{base}/ehr?subject_id={SUBJECT_IN_ADDRESS}&subject_namespace=mrn"
    ))
    .body(bytes::Bytes::new())?;
    let Err(failure) = engine.send(request).await else {
        return Err("the call completed".into());
    };
    let mut told = format!("{failure:?}");
    let mut cause: Option<&dyn Error> = Some(&failure);
    while let Some(error) = cause {
        told = format!("{told}\n{error}");
        cause = error.source();
    }
    assert!(!told.contains(SUBJECT_IN_ADDRESS), "{told}");
    assert!(!told.contains("subject_namespace"), "{told}");
    Ok(failure)
}

/// A server that reads one request, answers with `answer` and hangs up.
async fn answering_and_hanging_up(answer: &'static [u8]) -> Result<String, Box<dyn Error>> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0_u8; 4096];
            let _read = socket.read(&mut buf).await;
            let _sent = socket.write_all(answer).await;
        }
    });
    Ok(base)
}

#[tokio::test]
async fn a_refused_connection_does_not_tell_the_address() -> TestResult {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    drop(listener);
    let engine = ReqwestTransport::with_timeout(Duration::from_secs(30))?;
    let failure = failure_without_its_address(&engine, &base).await?;
    let TransportError::Send { source } = failure else {
        panic!("a refused connection is no timeout: {failure:?}");
    };
    assert!(
        source
            .downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_connect),
        "a consumer still tells a refused connection from another failure"
    );
    Ok(())
}

#[tokio::test]
async fn a_timeout_does_not_tell_the_address() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(30)))
        .mount(&server)
        .await;
    let engine = ReqwestTransport::with_timeout(Duration::from_millis(50))?;
    let failure = failure_without_its_address(&engine, &server.uri()).await?;
    assert!(
        matches!(failure, TransportError::Timeout { .. }),
        "{failure:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_answer_that_is_no_http_does_not_tell_the_address() -> TestResult {
    let base = answering_and_hanging_up(b"no http\r\n\r\n").await?;
    let engine = ReqwestTransport::with_timeout(Duration::from_secs(30))?;
    let failure = failure_without_its_address(&engine, &base).await?;
    assert!(
        matches!(failure, TransportError::Send { .. }),
        "{failure:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_answer_that_breaks_off_does_not_tell_the_address() -> TestResult {
    let base = answering_and_hanging_up(b"HTTP/1.1 200 OK\r\ncontent-length: 64\r\n\r\n{").await?;
    let whole = ReqwestTransport::with_timeout(Duration::from_secs(30))?;
    let bounded = whole.clone().with_max_body(1024);
    for engine in [whole, bounded] {
        let failure = failure_without_its_address(&engine, &base).await?;
        assert!(
            matches!(failure, TransportError::Send { .. }),
            "{failure:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_address_the_engine_cannot_use_is_not_told() -> TestResult {
    let engine = ReqwestTransport::with_timeout(Duration::from_secs(30))?;
    let failure = failure_without_its_address(&engine, "nohttp://127.0.0.1").await?;
    assert!(
        matches!(failure, TransportError::Send { .. }),
        "{failure:?}"
    );
    Ok(())
}
