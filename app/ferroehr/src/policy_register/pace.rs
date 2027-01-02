// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How long a policy listener waits: before it checks that its connection
//! still carries notifications, for the answer, for a connection, and
//! between two attempts.
//!
//! A connection a firewall or a failed host drops without a word gives no
//! error, and PostgreSQL promises a notification only to a session that is
//! there (<https://www.postgresql.org/docs/18/sql-notify.html>), so the
//! listener asks. No openEHR spec governs these waits: our own design (#8944).

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// The pause between two checks. With [`ANSWER_WITHIN`] it bounds how long a
/// silent connection goes unnoticed to ten seconds, for one short read every
/// five seconds of an idle instance.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// The longest a check waits for its answer: a healthy database answers in
/// milliseconds, and a shorter limit would call a briefly busy one lost.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// The longest an attempt to connect and listen takes: as long as a check,
/// since a database that cannot do it by then would fail the check too.
const CONNECT_WITHIN: Duration = Duration::from_secs(5);

/// The longest pause before another attempt: a slow database gets few
/// connections, and a recovered one is listened to again soon.
const LONGEST_RETRY: Duration = Duration::from_secs(8);

/// One wait of a listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Before the first check of a connection.
    FirstCheck,
    /// Before the check after an answered one.
    NextCheck,
    /// For the answer to a check.
    Answer,
    /// For a connection that listens.
    Connect,
    /// Before another attempt, this long.
    Retry(Duration),
}

/// The future of a [`Wait`], ready when the wait is over.
pub type Waiting = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What times a listener's waits.
pub trait Pace: fmt::Debug + Send + Sync {
    /// Starts `wait`.
    fn wait(&self, wait: Wait) -> Waiting;
}

/// The waits by the clock.
#[derive(Debug, Clone, Copy)]
pub struct Clocked {
    /// How long after a connection its first check comes.
    first_check: Duration,
}

impl Clocked {
    /// The waits of a process whose first check comes `offset` after each
    /// connection, at most one pause between two checks.
    #[must_use]
    pub fn starting(offset: Duration) -> Self {
        Self {
            first_check: offset.min(CHECK_EVERY),
        }
    }

    /// The waits of this process, its offset drawn at random, so processes
    /// that connect together after a restart of the database check apart.
    #[must_use]
    pub fn drawn() -> Self {
        Self::starting(CHECK_EVERY.mul_f64(rand::random::<f64>()))
    }

    /// How long `wait` takes.
    #[must_use]
    pub const fn length(&self, wait: Wait) -> Duration {
        match wait {
            Wait::FirstCheck => self.first_check,
            Wait::NextCheck => CHECK_EVERY,
            Wait::Answer => ANSWER_WITHIN,
            Wait::Connect => CONNECT_WITHIN,
            Wait::Retry(pause) => pause,
        }
    }
}

impl Pace for Clocked {
    fn wait(&self, wait: Wait) -> Waiting {
        Box::pin(tokio::time::sleep(self.length(wait)))
    }
}

/// The pause before the next attempt when `failures` came before this one
/// with no check answered in between: a second, doubled by each, at most
/// [`LONGEST_RETRY`].
pub(super) fn retry_after(failures: u32) -> Duration {
    Duration::from_secs(1)
        .saturating_mul(2_u32.saturating_pow(failures))
        .min(LONGEST_RETRY)
}

#[cfg(test)]
mod tests {
    use super::{CHECK_EVERY, Clocked, Wait, retry_after};
    use std::time::Duration;

    #[test]
    fn two_processes_check_apart_from_their_first_check_on() {
        let (one, other) = (
            Clocked::starting(Duration::from_secs(1)),
            Clocked::starting(Duration::from_secs(3)),
        );
        let moments = |process: Clocked| {
            let first = process.length(Wait::FirstCheck);
            [first, first + process.length(Wait::NextCheck)]
        };
        assert_eq!(moments(one), [1, 6].map(Duration::from_secs));
        assert_eq!(moments(other), [3, 8].map(Duration::from_secs));
    }

    #[test]
    fn no_first_check_comes_later_than_the_next_would() {
        let late = Clocked::starting(Duration::from_secs(60));
        assert_eq!(late.length(Wait::FirstCheck), CHECK_EVERY);
        assert!(Clocked::drawn().length(Wait::FirstCheck) <= CHECK_EVERY);
    }

    #[test]
    fn a_silent_connection_is_found_within_ten_seconds() {
        let pace = Clocked::drawn();
        let longest = pace.length(Wait::NextCheck) + pace.length(Wait::Answer);
        assert_eq!(longest, Duration::from_secs(10));
    }

    #[test]
    fn each_failure_doubles_the_pause_up_to_eight_seconds() {
        let pauses: Vec<u64> = (0..6).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(pauses, [1, 2, 4, 8, 8, 8]);
        assert_eq!(retry_after(u32::MAX), Duration::from_secs(8));
    }
}
