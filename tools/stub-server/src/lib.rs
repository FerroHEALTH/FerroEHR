// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `wiremock` server a test can always let go of.
//!
//! The drop of a [`wiremock::MockServer`] blocks its thread until a `tokio`
//! lock is read. When the test has used up its cooperative budget, `tokio`
//! answers that read as pending and leaves the wake-up to the scheduler, which
//! runs on the thread that is blocked. The test then hangs for good, and no
//! timeout of its runtime can end it. A thread of its own has no scheduler and
//! no budget. No specification governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "this crate is the one place that holds wiremock's own server"
)]

use std::fmt;
use std::ops::Deref;

/// A `wiremock` server that is verified and stopped on a thread of its own.
///
/// It reads as the [`wiremock::MockServer`] it holds, so a mock is mounted on
/// it as on that one.
pub struct MockServer(Option<wiremock::MockServer>);

impl MockServer {
    /// Starts a server on a free loopback port.
    pub async fn start() -> Self {
        Self(Some(wiremock::MockServer::start().await))
    }
}

impl fmt::Debug for MockServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MockServer").finish_non_exhaustive()
    }
}

impl Deref for MockServer {
    type Target = wiremock::MockServer;

    #[expect(
        clippy::expect_used,
        reason = "only the drop takes the server, and nothing reads it after"
    )]
    fn deref(&self) -> &wiremock::MockServer {
        self.0
            .as_ref()
            .expect("the server should be held until the drop")
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let server = self.0.take();
        let verified = std::thread::spawn(move || drop(server)).join();
        if let Err(unmet) = verified
            && !std::thread::panicking()
        {
            std::panic::resume_unwind(unmet);
        }
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};

    use super::MockServer;

    #[tokio::test]
    async fn a_server_is_let_go_with_no_budget_left() {
        let server = MockServer::start().await;
        while tokio::task::coop::has_budget_remaining() {
            tokio::task::coop::consume_budget().await;
        }
        drop(server);
    }

    #[tokio::test]
    #[should_panic(expected = "Verifications failed")]
    async fn an_unmet_expectation_fails_its_test() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }
}
