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
pub(crate) type Step = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// The seams a service runs, none by default.
#[derive(Clone, Default)]
pub(crate) struct Seams {
    after_admission: Option<Step>,
    after_gate: Option<Step>,
    before_objects_judged: Option<Step>,
    around_served_judged: Option<Step>,
    after_fence_copy: Option<Step>,
    before_fence_copy: Option<Step>,
    before_fence_check: Option<Step>,
    before_commit_check: Option<Step>,
}

impl std::fmt::Debug for Seams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seams")
            .field("after_admission", &self.after_admission.is_some())
            .field("after_gate", &self.after_gate.is_some())
            .field(
                "before_objects_judged",
                &self.before_objects_judged.is_some(),
            )
            .field("around_served_judged", &self.around_served_judged.is_some())
            .field("after_fence_copy", &self.after_fence_copy.is_some())
            .field("before_fence_copy", &self.before_fence_copy.is_some())
            .field("before_fence_check", &self.before_fence_check.is_some())
            .field("before_commit_check", &self.before_commit_check.is_some())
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

    /// Runs the seam before the objects a request names are judged, when one is
    /// installed.
    pub(crate) async fn before_objects_judged(&self) {
        if let Some(step) = &self.before_objects_judged {
            step().await;
        }
    }

    /// Runs the seam before the EHRs an emergency query served are judged, and
    /// again before its statement runs once more, when one is installed.
    pub(crate) async fn around_served_judged(&self) {
        if let Some(step) = &self.around_served_judged {
            step().await;
        }
    }

    /// Runs the seam before a recorded clinical write checks the access
    /// fences, after its last write, when one is installed.
    pub(crate) async fn before_fence_check(&self) {
        if let Some(step) = &self.before_fence_check {
            step().await;
        }
    }

    /// Runs the seam between a guarded write's statements in its transaction
    /// and the fence check before its commit, when one is installed.
    pub(crate) async fn before_commit_check(&self) {
        if let Some(step) = &self.before_commit_check {
            step().await;
        }
    }

    /// Runs the seam between the read of the access fences to copy and their
    /// copy into the clinical database, when one is installed.
    pub(crate) async fn before_fence_copy(&self) {
        if let Some(step) = &self.before_fence_copy {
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
    /// Runs the seam between a request's admission and its handler, when one
    /// is installed.
    pub async fn after_admission(&self) {
        if let Some(step) = &self.seams.after_admission {
            step().await;
        }
    }

    /// The same service, running `step` between the admission of each request
    /// that is decided before its handler runs and that handler: a test
    /// changes the policy there.
    #[must_use]
    pub fn with_after_admission_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.after_admission = Some(Arc::new(move || Box::pin(step())));
        self
    }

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

    /// The same service, running `step` before the objects a request names are
    /// judged, after its EHR was (#8838): a test changes the settings of the EHR there.
    #[must_use]
    pub fn with_before_objects_judged_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.before_objects_judged = Some(Arc::new(move || Box::pin(step())));
        self
    }

    /// The same service, running `step` between the rows of an emergency query and
    /// the judgement of their EHRs, and again before its statement runs once
    /// more (#8936): a test changes the settings of an EHR there.
    #[must_use]
    pub fn with_around_served_judged_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.around_served_judged = Some(Arc::new(move || Box::pin(step())));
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

    /// The same service, running `step` between the read of the access fences
    /// to copy and their copy into the clinical database (#6851): a test moves
    /// the epoch there, as another replica would.
    #[must_use]
    pub fn with_before_fence_copy_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.before_fence_copy = Some(Arc::new(move || Box::pin(step())));
        self
    }

    /// The same service, running `step` before each recorded clinical write
    /// checks the access fences, after its last write (#6851): a test
    /// withdraws a grant there to hold that the write is refused.
    #[must_use]
    pub fn with_before_fence_check_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.before_fence_check = Some(Arc::new(move || Box::pin(step())));
        self
    }

    /// The same service, running `step` between a guarded write's statements
    /// in its transaction and the fence check before its commit (#6851): a
    /// test withdraws a grant there to hold that the check refuses the write.
    #[must_use]
    pub fn with_before_commit_check_seam<F, Fut>(mut self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.seams.before_commit_check = Some(Arc::new(move || Box::pin(step())));
        self
    }

    /// The same service, running `step` between each read of the access fence
    /// key and epoch and its keeping (#6851): a test forgets the key there.
    #[must_use]
    pub fn with_after_fence_read_seam<F, Fut>(self, step: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.grants
            .set_after_fence_read(Arc::new(move || Box::pin(step())));
        self
    }
}
