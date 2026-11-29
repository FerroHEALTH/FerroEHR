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
    after_fence_copy: Option<Step>,
}

impl std::fmt::Debug for Seams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seams")
            .field("after_gate", &self.after_gate.is_some())
            .field("after_fence_copy", &self.after_fence_copy.is_some())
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

    /// Runs the seam between the copy of the access fences into the clinical
    /// database and the delete of the rows copied, when one is installed.
    pub(crate) async fn after_fence_copy(&self) {
        if let Some(step) = &self.after_fence_copy {
            step().await;
        }
    }
}

impl FerroEhrService {
    /// The same service, running `step` between each guarded clinical write's
    /// gate read and its commit statement (#6851): a test withdraws a grant
    /// there to hold that the commit checks the access fences.
    #[must_use]
    pub fn with_after_gate_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.after_gate = Some(Arc::new(move || Box::pin(step())));
        self
    }

    /// The same service, running `step` between the copy of the access fences
    /// into the clinical database and the delete of the rows it copied
    /// (#6851): a test stops the copy there, as a crash would.
    #[must_use]
    pub fn with_after_fence_copy_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.after_fence_copy = Some(Arc::new(move || Box::pin(step())));
        self
    }
}
