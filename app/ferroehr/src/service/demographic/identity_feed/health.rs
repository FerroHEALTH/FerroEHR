// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The health indicators of the feed: `pmir_feed` (#8342), whether it is whole,
//! and `pmir_refused_messages` (#5725), how many refused ITI-93 messages wait
//! for an operator.
//!
//! A refused message keeps the identifiers and record subjects it split
//! unresolved until an operator retries or settles it, so the indicator
//! reads `DEGRADED` once their number reaches `[pix] refused_degraded_at`.
//! The split fails closed and the instance still serves, so it never
//! withdraws readiness. Each check also records the
//! `pmir_messages_refused` gauge. No specification governs health probes:
//! our own design.

use std::sync::Arc;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

use super::standing::Standing;
use crate::service::FerroEhrService;

/// `pmir_refused_messages`, registered while `[pix]` is set.
#[derive(Debug)]
pub struct RefusedMessagesHealth {
    service: Arc<FerroEhrService>,
    degraded_at: u32,
}

impl RefusedMessagesHealth {
    /// Constructs over `service`, reading `DEGRADED` from `degraded_at`
    /// refused messages on.
    #[must_use]
    pub fn new(service: Arc<FerroEhrService>, degraded_at: u32) -> Self {
        Self {
            service,
            degraded_at,
        }
    }
}

impl HealthIndicator for RefusedMessagesHealth {
    fn name(&self) -> &'static str {
        "pmir_refused_messages"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.service.pmir_refused_count().await {
                Ok(count) => judge(count, self.degraded_at),
                Err(error) => {
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "health: the refused ITI-93 messages could not be counted"
                    );
                    Outcome::degraded("the refused ITI-93 messages could not be counted")
                }
            }
        })
    }
}

/// The outcome of `count` refused messages against the threshold
/// `degraded_at`.
fn judge(count: u64, degraded_at: u32) -> Outcome {
    if count >= u64::from(degraded_at) {
        Outcome::degraded(format!(
            "{count} refused ITI-93 messages keep the identifiers they split unresolved: list \
             them with GET /admin/pmir/messages or `ferroehr pmir list`, then retry or settle each"
        ))
    } else {
        Outcome::up()
    }
}

/// `pmir_feed`, registered while `[pix]` is set (#8342).
///
/// It reads `DEGRADED` while the feed is stopped at the Registry or the tied
/// patients are read back, so what FerroEHR holds of a merge or its undoing may
/// be old. The instance still serves, so it never withdraws readiness.
#[derive(Debug)]
pub struct FeedHealth(Arc<FerroEhrService>);

impl FeedHealth {
    /// Constructs over `service`.
    #[must_use]
    pub fn new(service: Arc<FerroEhrService>) -> Self {
        Self(service)
    }
}

impl HealthIndicator for FeedHealth {
    fn name(&self) -> &'static str {
        "pmir_feed"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.0.pmir_standing().await {
                Ok(standing) => stands(standing.as_ref()),
                Err(error) => {
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "health: whether the PMIR feed is whole could not be read"
                    );
                    Outcome::degraded(
                        "whether the patient identity feed is whole could not be read",
                    )
                }
            }
        })
    }
}

/// The outcome of the feed's `standing`.
fn stands(standing: Option<&Standing>) -> Outcome {
    let Some(standing) = standing else {
        return Outcome::degraded("the patient identity feed has not been checked yet");
    };
    let Some(since) = standing.behind_since() else {
        return Outcome::up();
    };
    let missing = "merges, their undoing and changed identifiers may be missing";
    if standing.stopped_since.is_some() {
        let next = if standing.resumes {
            "it is switched on again by itself"
        } else {
            "the Registry does not state that it goes on where it stopped, so switch the \
             subscription on there"
        };
        Outcome::degraded(format!(
            "the patient identity feed is stopped, and {missing} since {since}: {next}"
        ))
    } else {
        Outcome::degraded(format!(
            "catching up: {} of {} tied patients are read back, and until the last {missing} \
             since {since}",
            standing.patients_read, standing.patients_total
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Standing, judge, stands};
    use ferrohealth_health::document::State;

    #[test]
    fn the_indicator_degrades_from_the_threshold_on() {
        assert_eq!(judge(0, 1).state(), State::Up);
        assert_eq!(judge(1, 1).state(), State::Degraded);
        assert_eq!(judge(2, 3).state(), State::Up);
        assert_eq!(judge(3, 3).state(), State::Degraded);
    }

    #[test]
    fn the_feed_is_up_only_once_everybody_was_read_back() {
        let at = |second| jiff::Timestamp::from_second(second).ok();
        assert_eq!(stands(None).state(), State::Degraded);
        let mut standing = Standing {
            stopped_since: at(1_000),
            ..Standing::default()
        };
        let told = |standing: &Standing| stands(Some(standing)).detail().map(str::to_owned);
        assert!(told(&standing).is_some_and(|d| d.contains("switch the subscription on there")));
        standing.resumes = true;
        assert!(told(&standing).is_some_and(|d| d.contains("1970-01-01T00:16:40Z")));
        standing = Standing {
            reading_since: at(2_000),
            behind_from: at(1_000),
            patients_read: 3,
            patients_total: 9,
            ..Standing::default()
        };
        assert!(told(&standing).is_some_and(|d| d.starts_with("catching up: 3 of 9")));
        standing.reading_since = None;
        standing.behind_until = at(3_000);
        assert_eq!(stands(Some(&standing)).state(), State::Up);
    }
}
