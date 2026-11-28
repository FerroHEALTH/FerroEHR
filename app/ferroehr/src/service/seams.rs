// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The points of a request where a test changes the store between two of the
//! service's steps, so a race that a load test would hit by chance is held
//! by a test every run. A service runs none unless one is installed. No
//! openEHR spec governs them: our own design.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::service::FerroEhrService;

/// What a seam runs.
type Step = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// The seams a service runs, none by default.
#[derive(Clone, Default)]
pub(crate) struct Seams {
    after_gate: Option<Step>,
}

impl std::fmt::Debug for Seams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seams")
            .field("after_gate", &self.after_gate.is_some())
            .finish()
    }
}

impl Seams {
    /// Runs the seam between a guarded write's gate read and its commit
    /// statement, when one is installed.
    pub(crate) async fn after_gate(&self) {
        if let Some(step) = &self.after_gate {
            step().await;
        }
    }
}

impl FerroEhrService {
    /// The same service, running `step` between each guarded clinical write's
    /// gate read and its commit statement (#6851): a test withdraws a grant
    /// there to hold that the commit re-reads the party store's revisions.
    #[must_use]
    pub fn with_after_gate_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.after_gate = Some(Arc::new(move || Box::pin(step())));
        self
    }
}
