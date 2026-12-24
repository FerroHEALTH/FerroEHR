// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `wiremock` server a test can always let go of.
//!
//! The drop of a [`MockServer`] blocks its thread until a `tokio` lock is
//! read. When the test has used up its cooperative budget, `tokio` answers
//! that read as pending and leaves the wake-up to the scheduler, which runs on
//! the thread that is blocked. The test then hangs for good, and no timeout of
//! its runtime can end it. A thread of its own has no scheduler and no budget.

use std::ops::Deref;

use wiremock::MockServer;

/// A `wiremock` server that is verified and stopped on a thread of its own.
pub(crate) struct Stub(Option<MockServer>);

impl From<MockServer> for Stub {
    fn from(server: MockServer) -> Self {
        Self(Some(server))
    }
}

impl Deref for Stub {
    type Target = MockServer;

    fn deref(&self) -> &MockServer {
        self.0.as_ref().expect("only the drop takes the server")
    }
}

impl Drop for Stub {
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

#[tokio::test]
async fn a_stub_is_let_go_with_no_budget_left() {
    let stub = Stub::from(MockServer::start().await);
    while tokio::task::coop::has_budget_remaining() {
        tokio::task::coop::consume_budget().await;
    }
    drop(stub);
}

#[tokio::test]
#[should_panic(expected = "Verifications failed")]
async fn an_unmet_expectation_of_a_stub_fails_its_test() {
    let stub = Stub::from(MockServer::start().await);
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .respond_with(wiremock::ResponseTemplate::new(200))
        .expect(1)
        .mount(&stub)
        .await;
}
