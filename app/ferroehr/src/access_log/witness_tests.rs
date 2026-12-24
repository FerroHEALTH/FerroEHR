// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The witness client against a stub witness that answers as
//! `ehds-logging`'s witness contract writes each answer (#7059).

use std::time::{Duration, Instant};

use ehds_logging::witness::http::{DepositAnswer, HeldCheckpoint, Problem, WitnessRefusal};
use ferrohealth_config::units;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::config::endpoint::{EndpointSection, RetrySection};
use serde_json::value::RawValue;
use stub_server::MockServer;
use wiremock::matchers::{body_bytes, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use super::{Witness, WitnessError};
use crate::access_log::config::WitnessConfig;

/// The checkpoint JSON a deposit sends; the witness reads it as bytes.
const CHECKPOINT: &[u8] = br#"{"system_id":"ferroehr-test","sequence":7}"#;

/// A held checkpoint as the witness writes it in a `201` or `200` and in the
/// `held` member of a `409`, in the contract's own type.
fn held() -> HeldCheckpoint {
    HeldCheckpoint {
        system_id: "ferroehr-test".to_owned(),
        sequence: 7,
        depositor: "ferroehr".to_owned(),
        received: "2026-12-05T12:00:00Z".parse().expect("an instant"),
        checkpoint: RawValue::from_string(String::from_utf8(CHECKPOINT.to_vec()).expect("UTF-8"))
            .expect("the checkpoint is JSON"),
    }
}

/// A refusal as RFC 9457 problem details, in the contract's own type.
fn problem(status: u16, title: &str) -> Problem {
    Problem {
        kind: "about:blank".to_owned(),
        title: title.to_owned(),
        status,
        detail: "probe".to_owned(),
        held: None,
    }
}

/// The witness at `server`, tried `attempts` times with a 10 ms backoff up
/// to `max_backoff`.
fn witness(server: &MockServer, attempts: u32, max_backoff: units::Duration) -> Witness {
    witness_at(&format!("{}/audit", server.uri()), attempts, max_backoff)
}

/// The witness at `url`, tried `attempts` times with a 10 ms backoff up to
/// `max_backoff`.
fn witness_at(url: &str, attempts: u32, max_backoff: units::Duration) -> Witness {
    let config = WitnessConfig {
        endpoint: EndpointSection {
            url: SecretUrl::new(url.to_owned()),
            retry: RetrySection {
                max_attempts: attempts,
                initial_backoff: units::Duration::from_millis(10),
                max_backoff,
            },
            ..EndpointSection::default()
        },
    };
    Witness::new(&config).expect("the witness client builds")
}

/// A stub that answers every deposit at the contract's path with `answer`.
async fn answering(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/audit/access-log-checkpoints"))
        .and(header("content-type", "application/json"))
        .and(body_bytes(CHECKPOINT))
        .respond_with(answer)
        .mount(&server)
        .await;
    server
}

/// `201`: the checkpoint is now held.
#[tokio::test]
async fn a_201_is_held() {
    let server = answering(ResponseTemplate::new(201).set_body_json(held())).await;
    let answer = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect("held");
    assert!(matches!(answer, DepositAnswer::Held(h) if h.sequence == 7));
}

/// `200`: the same checkpoint was held already, which a replica or a second
/// run sends again.
#[tokio::test]
async fn a_200_is_already_held() {
    let server = answering(ResponseTemplate::new(200).set_body_json(held())).await;
    let answer = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect("already held");
    assert!(matches!(answer, DepositAnswer::AlreadyHeld(_)));
}

/// `409`: another checkpoint is held at the position. It is a contradiction,
/// carrying the held checkpoint, and it is never tried again.
#[tokio::test]
async fn a_409_is_a_contradiction_with_the_held_checkpoint() {
    let mut body = problem(409, "Conflict");
    body.held = Some(held());
    let server = answering(
        ResponseTemplate::new(409)
            .insert_header("content-type", "application/problem+json")
            .set_body_json(body),
    )
    .await;
    let error = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect_err("a contradiction");
    assert!(error.is_contradiction(), "{error:?}");
    match error {
        WitnessError::Answer {
            attempts,
            refusal: WitnessRefusal::Contradiction(problem),
        } => {
            assert_eq!(attempts, 1, "a contradiction is not tried again");
            assert_eq!(problem.held.map(|h| h.sequence), Some(7));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(server.received_requests().await.map(|r| r.len()), Some(1));
}

/// `400`, `403` and `422`: the witness refused the deposit itself, which is
/// never tried again.
#[tokio::test]
async fn a_400_403_or_422_is_a_refusal_tried_once() {
    for (status, title) in [
        (400, "Bad Request"),
        (403, "Forbidden"),
        (422, "Unprocessable Content"),
    ] {
        let server =
            answering(ResponseTemplate::new(status).set_body_json(problem(status, title))).await;
        let error = witness(&server, 3, units::Duration::from_secs(1))
            .deposit(CHECKPOINT)
            .await
            .expect_err("a refusal");
        assert!(error.is_refusal(), "{status}: {error:?}");
        assert!(!error.is_contradiction(), "{status}");
        assert_eq!(
            server.received_requests().await.map(|r| r.len()),
            Some(1),
            "{status} is not tried again"
        );
    }
}

/// `503`: the witness's store cannot answer. The client tries again up to
/// its bound and then reports the store unavailable with its tries.
#[tokio::test]
async fn a_503_is_tried_up_to_the_bound_then_unavailable() {
    let server =
        answering(ResponseTemplate::new(503).set_body_json(problem(503, "Service Unavailable")))
            .await;
    let error = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect_err("unavailable");
    assert!(
        matches!(
            error,
            WitnessError::Answer {
                attempts: 3,
                refusal: WitnessRefusal::Unavailable(_)
            }
        ),
        "{error:?}"
    );
    assert_eq!(server.received_requests().await.map(|r| r.len()), Some(3));
}

/// A `503` with `Retry-After` is tried again no earlier than the wait it
/// names, and a later `201` holds the checkpoint.
#[tokio::test]
async fn a_503_with_retry_after_waits_that_long_before_the_next_try() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/audit/access-log-checkpoints"))
        .respond_with(
            ResponseTemplate::new(503)
                .insert_header("retry-after", "1")
                .set_body_json(problem(503, "Service Unavailable")),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/audit/access-log-checkpoints"))
        .respond_with(ResponseTemplate::new(201).set_body_json(held()))
        .mount(&server)
        .await;
    let started = Instant::now();
    let answer = witness(&server, 3, units::Duration::from_secs(2))
        .deposit(CHECKPOINT)
        .await
        .expect("held on the second try");
    assert!(matches!(answer, DepositAnswer::Held(_)));
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "the second try came before the Retry-After wait: {:?}",
        started.elapsed()
    );
}

/// A `Retry-After` longer than the run's longest backoff ends the run, and
/// the next deposit is held back until it has passed, without a request.
#[tokio::test]
async fn a_retry_after_past_the_bound_holds_the_next_deposit_back() {
    let server = answering(
        ResponseTemplate::new(503)
            .insert_header("retry-after", "120")
            .set_body_json(problem(503, "Service Unavailable")),
    )
    .await;
    let witness = witness(&server, 3, units::Duration::from_secs(1));
    let first = witness.deposit(CHECKPOINT).await.expect_err("unavailable");
    assert!(
        matches!(first, WitnessError::Answer { attempts: 1, .. }),
        "{first:?}"
    );
    assert!(witness.not_before().is_some(), "the wait is kept");
    let second = witness.deposit(CHECKPOINT).await.expect_err("held back");
    assert!(matches!(second, WitnessError::Waiting { .. }), "{second:?}");
    assert_eq!(
        server.received_requests().await.map(|r| r.len()),
        Some(1),
        "no request is sent while the wait holds"
    );
}

/// A witness that cannot be reached is tried up to the bound and reported
/// unreachable with its tries.
#[tokio::test]
async fn an_unreachable_witness_is_tried_up_to_the_bound() {
    // A port nothing listens on: bound once, then given back.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let witness = witness_at(
        &format!("http://127.0.0.1:{port}/audit"),
        2,
        units::Duration::from_secs(1),
    );
    let error = witness.deposit(CHECKPOINT).await.expect_err("unreachable");
    assert!(
        matches!(error, WitnessError::Send { attempts: 2, .. }),
        "{error:?}"
    );
}

/// A status outside the contract, and a body that does not read as its
/// status says, are typed answers, never a silent success.
#[tokio::test]
async fn an_answer_outside_the_contract_is_an_error() {
    let server = answering(ResponseTemplate::new(418)).await;
    let error = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect_err("unexpected");
    assert!(
        matches!(
            error,
            WitnessError::Answer {
                refusal: WitnessRefusal::Unexpected { .. },
                ..
            }
        ),
        "{error:?}"
    );

    let server = answering(ResponseTemplate::new(201).set_body_string("not json")).await;
    let error = witness(&server, 3, units::Duration::from_secs(1))
        .deposit(CHECKPOINT)
        .await
        .expect_err("unreadable");
    assert!(
        matches!(
            error,
            WitnessError::Answer {
                refusal: WitnessRefusal::Unreadable { .. },
                ..
            }
        ),
        "{error:?}"
    );
}
