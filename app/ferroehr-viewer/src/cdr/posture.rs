// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The count of open production safeguards, which the band of every page
//! names, read from the CDR's full status and kept for a minute.
//!
//! The endpoint is off by default and can be for administrators alone. That
//! it is off holds for everybody, so one answer serves the process; a count
//! or a refusal is one user's and is kept for that user's session alone. No
//! specification governs this: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::cdr::{Cdr, Credential, FailureKind};

/// How long an answer is used before the CDR is asked again.
const HELD_FOR: Duration = Duration::from_secs(60);

/// One user's session: who signed in, and when.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Whose {
    /// The subject at the provider, or the CDR account's user name.
    pub subject: String,
    /// When they signed in, in Unix seconds.
    pub since: i64,
}

/// What the CDR last answered.
#[derive(Debug, Clone, Default)]
pub(super) struct Postures(Arc<Mutex<Answers>>);

/// The answers kept.
#[derive(Debug, Default)]
struct Answers {
    /// When the endpoint last answered that it is off.
    off: Option<Instant>,
    /// Each session's answer: when it was read, and the count, `None` for a
    /// user the CDR refused.
    counts: BTreeMap<Whose, (Instant, Option<usize>)>,
}

impl Postures {
    /// The answer that still holds for `whose` at `now`; the outer `None` when the CDR has to be
    /// asked.
    fn held(&self, whose: &Whose, now: Instant) -> Option<Option<usize>> {
        let answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if answers.off.is_some_and(|read| holds(read, now)) {
            return Some(None);
        }
        answers
            .counts
            .get(whose)
            .filter(|(read, _)| holds(*read, now))
            .map(|(_, count)| *count)
    }

    /// Keeps that the endpoint is off.
    fn keep_off(&self, now: Instant) {
        let mut answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        answers.off = Some(now);
        answers.counts.clear();
    }

    /// Keeps `count` for `whose`, and drops every answer that no longer holds.
    fn keep(&self, whose: Whose, count: Option<usize>, now: Instant) {
        let mut answers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        answers.off = None;
        answers.counts.retain(|_, (read, _)| holds(*read, now));
        answers.counts.insert(whose, (now, count));
    }
}

/// Whether an answer read at `read` still holds at `now`.
fn holds(read: Instant, now: Instant) -> bool {
    now.saturating_duration_since(read) < HELD_FOR
}

impl Cdr {
    /// The count of production safeguards the CDR reports as open to the user
    /// of `whose`; `None` when its full status is off, refuses them or does
    /// not read.
    pub async fn open_safeguards(&self, whose: Whose, credential: &Credential) -> Option<usize> {
        let now = Instant::now();
        if let Some(count) = self.postures.held(&whose, now) {
            return count;
        }
        match self.full_status(credential).await {
            Ok(full) => {
                let count = Some(full.deployment.gaps.len());
                self.postures.keep(whose, count, now);
                count
            }
            Err(error) => {
                let failure = error.failure();
                tracing::debug!(kind = ?failure.kind, status = ?failure.status, "the CDR's full status did not read");
                if error.switched_off() {
                    self.postures.keep_off(now);
                } else if failure.kind == FailureKind::Forbidden {
                    self.postures.keep(whose, None, now);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whose(subject: &str) -> Whose {
        Whose {
            subject: subject.to_owned(),
            since: 1,
        }
    }

    #[test]
    fn an_endpoint_that_is_off_is_asked_once_a_minute_for_everybody() {
        let postures = Postures::default();
        let read = Instant::now();
        assert_eq!(None, postures.held(&whose("a"), read));
        postures.keep_off(read);
        let soon = read + Duration::from_secs(59);
        assert_eq!(Some(None), postures.held(&whose("a"), soon));
        assert_eq!(Some(None), postures.held(&whose("b"), soon));
        assert_eq!(None, postures.held(&whose("a"), read + HELD_FOR));
    }

    #[test]
    fn a_count_is_never_another_sessions() {
        let postures = Postures::default();
        let read = Instant::now();
        postures.keep(whose("admin"), Some(2), read);
        assert_eq!(Some(Some(2)), postures.held(&whose("admin"), read));
        assert_eq!(None, postures.held(&whose("nurse"), read));
        let later = Whose {
            since: 2,
            ..whose("admin")
        };
        assert_eq!(None, postures.held(&later, read), "another sign-in");
        postures.keep(whose("nurse"), None, read);
        assert_eq!(Some(None), postures.held(&whose("nurse"), read));
        assert_eq!(Some(Some(2)), postures.held(&whose("admin"), read));
    }
}
