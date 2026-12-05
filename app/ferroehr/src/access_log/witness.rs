// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The deposit of the access log's checkpoints with an external witness
//! (`[audit.access_log.witness]`, #7059).
//!
//! A checkpoint published only where this system can write shows a removal of
//! the newest entries until the same person removes the published copy. A
//! witness outside this system's control (FerroAUDIT's) holds each deposited
//! checkpoint append-only and refuses a different one at a `(system_id,
//! sequence)` it already holds, so a verifier can check the log against a
//! copy the CDR cannot alter. The request and the answers are `ehds-logging`'s
//! witness contract ([`witness::http`]): [`witness::http::deposit_path`] names
//! the resource and [`witness::http::read_deposit`] reads every answer.
//!
//! One deposit is tried at most `retry.max_attempts` times, after each
//! transport failure or `503`, waiting the backoff of `[endpoint.retry]` or
//! the witness's `Retry-After` (RFC 9110 §10.2.3), whichever is longer. A wait
//! longer than `retry.max_backoff` ends the run, and no deposit is sent until
//! it has passed. No specification governs a checkpoint witness or its
//! client: our own design, on Regulation (EU) 2016/679 Art 32(1)(b) and
//! Regulation (EU) 2025/327 Art 9.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ehds_logging::witness::{self, http::DepositAnswer, http::WitnessRefusal};
use ferrohealth_smart::client::outbound::{OutboundClient, OutboundError, SendError};
use ferrohealth_smart::config::ServerTls;
use ferrohealth_smart::config::endpoint::{EndpointSection, RetrySection};
use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderMap, Method, StatusCode};
use jiff::Timestamp;
use url::Url;

use crate::access_log::config::WitnessConfig;

/// The configuration key of the witness's endpoint, which every boot refusal
/// and log line names.
const KEY: &str = "audit.access_log.witness.endpoint";

/// Why a checkpoint was not held by the witness.
#[derive(Debug, thiserror::Error)]
pub enum WitnessError {
    /// The endpoint table could not be turned into a client.
    #[error("the [{KEY}] table does not build a client")]
    Endpoint(#[source] OutboundError),
    /// The endpoint's URL does not take the deposit path.
    #[error("the [{KEY}] url does not take the deposit path")]
    Url(#[source] url::ParseError),
    /// The witness answered with a refusal, a contradiction, an unavailable
    /// store after the last try, or an answer outside its contract.
    #[error("the access-log witness did not hold the checkpoint after {attempts} tries")]
    Answer {
        /// The tries made in this run.
        attempts: u32,
        /// What the witness answered last.
        #[source]
        refusal: WitnessRefusal,
    },
    /// The witness could not be reached on the last try, or no token for it
    /// could be obtained.
    #[error("the access-log witness could not be reached after {attempts} tries")]
    Send {
        /// The tries made in this run.
        attempts: u32,
        /// Why the last try got no answer.
        #[source]
        source: SendError,
    },
    /// An earlier answer asked for a wait that has not passed yet.
    #[error("the access-log witness asked to wait until {until} before the next deposit")]
    Waiting {
        /// The instant before which no deposit is sent.
        until: Timestamp,
    },
}

impl WitnessError {
    /// Whether the witness holds another checkpoint at this one's position:
    /// either this system rewrote a checkpoint it published, or the witness
    /// holds one this system never wrote.
    #[must_use]
    pub const fn is_contradiction(&self) -> bool {
        matches!(
            self,
            Self::Answer {
                refusal: WitnessRefusal::Contradiction(_),
                ..
            }
        )
    }

    /// Whether the witness refused the deposit itself (`400`, `403`, `422`),
    /// which sending it again does not change.
    #[must_use]
    pub const fn is_refusal(&self) -> bool {
        matches!(
            self,
            Self::Answer {
                refusal: WitnessRefusal::Refused(_),
                ..
            }
        )
    }
}

/// The client of one witness: its single-try outbound client, the deposit
/// URL, the run's retry table and the instant an earlier `Retry-After` holds
/// the next deposit back to.
#[derive(Debug, Clone)]
pub struct Witness {
    client: Arc<OutboundClient>,
    deposit: Url,
    retry: RetrySection,
    not_before: Arc<Mutex<Option<Timestamp>>>,
}

impl Witness {
    /// The witness `config` names.
    ///
    /// # Errors
    /// [`WitnessError::Endpoint`] when the endpoint table builds no client and
    /// [`WitnessError::Url`] when its URL does not take the deposit path; boot
    /// validation refuses an incomplete table first.
    pub fn new(config: &WitnessConfig) -> Result<Self, WitnessError> {
        // NOTE: our own design; this module tries a deposit itself so it can wait the
        // witness's Retry-After, so the outbound client sends each try once.
        let once = EndpointSection {
            retry: RetrySection {
                max_attempts: 1,
                ..config.endpoint.retry
            },
            ..config.endpoint.clone()
        };
        let client =
            OutboundClient::build(&once, KEY, &ServerTls).map_err(WitnessError::Endpoint)?;
        let deposit = Url::parse(&witness::http::deposit_path(client.url().as_str()))
            .map_err(WitnessError::Url)?;
        Ok(Self {
            client: Arc::new(client),
            deposit,
            retry: config.endpoint.retry,
            not_before: Arc::new(Mutex::new(None)),
        })
    }

    /// The instant before which no deposit is sent, while an earlier
    /// `Retry-After` holds.
    #[must_use]
    pub fn not_before(&self) -> Option<Timestamp> {
        *self
            .not_before
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Deposit `checkpoint`, the JSON of one checkpoint exactly as it is
    /// published, trying again after a transport failure or a `503` as the
    /// retry table and the witness's `Retry-After` allow.
    ///
    /// # Errors
    /// [`WitnessError::Waiting`] while an earlier wait holds,
    /// [`WitnessError::Answer`] for an answer other than `201` or `200`, and
    /// [`WitnessError::Send`] when the last try got no answer.
    pub async fn deposit(&self, checkpoint: &[u8]) -> Result<DepositAnswer, WitnessError> {
        if let Some(until) = self.not_before().filter(|until| *until > Timestamp::now()) {
            return Err(WitnessError::Waiting { until });
        }
        let mut delays = self.retry.delays();
        let mut attempts: u32 = 0;
        loop {
            attempts = attempts.saturating_add(1);
            let (outcome, asked) = self.try_once(checkpoint).await;
            let again = match &outcome {
                Ok(_) => false,
                Err(Tried::Answer(refusal)) => matches!(refusal, WitnessRefusal::Unavailable(_)),
                Err(Tried::Send(error)) => matches!(error, SendError::Transport(_)),
            };
            let backoff = if again { delays.next() } else { None };
            let wait = match (backoff, asked) {
                (Some(backoff), Some(asked)) => Some(backoff.max(asked)),
                (Some(backoff), None) => Some(backoff),
                (None, _) => None,
            };
            match wait {
                // NOTE: RFC 9110 §10.2.3; a wait past the run's longest backoff is kept for
                // the next run instead of holding this one open.
                Some(wait) if wait <= self.retry.max_backoff.get() => {
                    tracing::warn!(
                        attempts,
                        wait_ms = wait.as_millis(),
                        "retrying the deposit of an access-log checkpoint with the witness"
                    );
                    tokio::time::sleep(wait).await;
                }
                _ => {
                    self.hold_back(asked);
                    return outcome.map_err(|tried| tried.into_error(attempts));
                }
            }
        }
    }

    /// Keep the wait an answer asked for, so the next run does not deposit
    /// before it; clear it otherwise.
    fn hold_back(&self, asked: Option<Duration>) {
        let until = asked.and_then(|wait| {
            jiff::SignedDuration::try_from(wait)
                .ok()
                .and_then(|wait| Timestamp::now().checked_add(wait).ok())
        });
        *self
            .not_before
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = until;
    }

    /// One try: the answer as the witness contract reads it, and the wait
    /// its `Retry-After` names.
    async fn try_once(
        &self,
        checkpoint: &[u8],
    ) -> (Result<DepositAnswer, Tried>, Option<Duration>) {
        let sent = self
            .client
            .send(&Method::POST, &self.deposit, |request| {
                request
                    .header(CONTENT_TYPE, witness::http::JSON)
                    .header(
                        ACCEPT,
                        format!("{}, {}", witness::http::JSON, witness::http::PROBLEM),
                    )
                    .body(checkpoint.to_vec())
            })
            .await;
        let answer = match sent {
            Ok(answer) => answer,
            Err(error) => return (Err(Tried::Send(without_url(error))), None),
        };
        let status = answer.status();
        let asked = (status == StatusCode::SERVICE_UNAVAILABLE)
            .then(|| retry_after(answer.headers(), Timestamp::now()))
            .flatten();
        let body = match answer.bytes().await {
            Ok(body) => body,
            Err(error) => {
                return (
                    Err(Tried::Send(SendError::Transport(error.without_url()))),
                    asked,
                );
            }
        };
        (
            witness::http::read_deposit(status, &body).map_err(Tried::Answer),
            asked,
        )
    }
}

/// What one try came to when it did not succeed.
enum Tried {
    /// The witness answered something other than `201` or `200`.
    Answer(WitnessRefusal),
    /// The try got no answer.
    Send(SendError),
}

impl Tried {
    fn into_error(self, attempts: u32) -> WitnessError {
        match self {
            Self::Answer(refusal) => WitnessError::Answer { attempts, refusal },
            Self::Send(source) => WitnessError::Send { attempts, source },
        }
    }
}

/// `error` with the URL taken out of a transport error, so no credential in
/// the witness's URL reaches a log line.
fn without_url(error: SendError) -> SendError {
    match error {
        SendError::Transport(error) => SendError::Transport(error.without_url()),
        other => other,
    }
}

/// The wait the `Retry-After` field of `headers` names, counted from `now`
/// (RFC 9110 §10.2.3), read by `ihe-atna`'s parser; `None` for a field that
/// is absent, unreadable or names no wait past `now`, so the backoff applies.
fn retry_after(headers: &HeaderMap, now: Timestamp) -> Option<Duration> {
    ihe_atna::retry_after::delay(headers, now)
}

#[cfg(test)]
#[path = "witness_tests.rs"]
mod tests;
