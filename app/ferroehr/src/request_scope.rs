// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The caller of the running request, carried in one task-local scope per
//! request (#7138).
//!
//! The scope holds the protocol adapter's own record of the caller, its
//! roles, its binding record and the facilities its commits name, its
//! committer, its patient and its capabilities. The module that owns each
//! value reads it here and keeps the setter of that value, which runs its
//! future in a copy of the scope around it with that one value changed, so
//! the innermost setting of each value is the one read. One scope swaps one
//! slot on every poll of the request. No openEHR spec governs how a request
//! carries its context: our own design.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use futures::FutureExt as _;
use uuid::Uuid;

use crate::aql::sql::composition_reads::CompositionReads;
use crate::party_binding::grants::capabilities::Capabilities;
use crate::system_log::access_context::FacilitySink;
use crate::system_log::binding::BindingRecord;
use crate::versioning::committer::CommitterIdentity;

tokio::task_local! {
    /// The caller of the running request.
    static SCOPE: RequestScope;
}

/// What the running request knows of its caller; each value is empty until
/// a setter sets it, as it reads outside every request.
#[derive(Clone, Default)]
pub struct RequestScope {
    /// The protocol adapter's own record of the caller, which this crate
    /// carries and never reads.
    pub(crate) caller: Option<Arc<dyn Any + Send + Sync>>,
    /// The roles the caller holds (#3239).
    pub(crate) roles: Vec<String>,
    /// How the caller was bound.
    pub(crate) binding: Option<BindingRecord>,
    /// Where the facilities the request's commits name are gathered.
    pub(crate) facilities: Option<FacilitySink>,
    /// The committer the request's commits record.
    pub(crate) committer: Option<CommitterIdentity>,
    /// The `PERSON` the caller is the patient of.
    pub(crate) patient: Option<Uuid>,
    /// The capabilities of the caller.
    pub(crate) capabilities: Option<Arc<Capabilities>>,
    /// Says which templates the caller's credential reads COMPOSITIONs of, asked by
    /// the few writes that need it.
    pub(crate) composition_reads: Option<fn() -> CompositionReads>,
}

impl fmt::Debug for RequestScope {
    /// Which values are set, and none of what they hold.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestScope")
            .field("caller", &self.caller.is_some())
            .field("roles", &self.roles.len())
            .field("binding", &self.binding.is_some())
            .field("facilities", &self.facilities.is_some())
            .field("committer", &self.committer.is_some())
            .field("patient", &self.patient.is_some())
            .field("capabilities", &self.capabilities.is_some())
            .field("composition_reads", &self.composition_reads.is_some())
            .finish()
    }
}

impl RequestScope {
    /// The scope of the running request; empty outside a request.
    #[must_use]
    pub fn current() -> Self {
        SCOPE.try_with(Clone::clone).unwrap_or_default()
    }

    /// This scope with the protocol adapter's record of the caller `caller`,
    /// which [`caller`] returns.
    #[must_use]
    pub fn with_caller<T: Any + Send + Sync>(mut self, caller: Arc<T>) -> Self {
        self.caller = Some(caller);
        self
    }

    /// This scope with no record of the caller.
    #[must_use]
    pub fn without_caller(mut self) -> Self {
        self.caller = None;
        self
    }

    /// This scope with the caller's `roles`.
    #[must_use]
    pub fn with_roles(mut self, roles: Vec<String>) -> Self {
        self.roles = roles;
        self
    }

    /// This scope with the caller's `binding`.
    #[must_use]
    pub fn with_binding(mut self, binding: Option<BindingRecord>) -> Self {
        self.binding = binding;
        self
    }

    /// This scope gathering into `sink` the facilities its commits name.
    #[must_use]
    pub fn with_facilities(mut self, sink: FacilitySink) -> Self {
        self.facilities = Some(sink);
        self
    }

    /// This scope with the committer `identity`.
    #[must_use]
    pub fn with_committer(mut self, identity: Option<CommitterIdentity>) -> Self {
        self.committer = identity;
        self
    }

    /// This scope as a request of the patient whose `PERSON` is `patient`.
    #[must_use]
    pub fn with_patient(mut self, patient: Option<Uuid>) -> Self {
        self.patient = patient;
        self
    }

    /// This scope with the caller's `capabilities`.
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: Arc<Capabilities>) -> Self {
        self.capabilities = Some(capabilities);
        self
    }

    /// This scope with `reads`, which says within it the templates the caller's
    /// credential reads COMPOSITIONs of.
    #[must_use]
    pub fn with_composition_reads(mut self, reads: fn() -> CompositionReads) -> Self {
        self.composition_reads = Some(reads);
        self
    }
}

/// Runs `fut` in `scope`, which every value's reader reads.
pub fn run<F: Future>(scope: RequestScope, fut: F) -> impl Future<Output = F::Output> {
    SCOPE.scope(scope, fut)
}

/// Runs `fut` in the scope around it, empty outside a request, with `edit`
/// applied, as it stands when `fut` first runs.
pub(crate) fn overriding<F: Future>(
    edit: impl FnOnce(&mut RequestScope),
    fut: F,
) -> impl Future<Output = F::Output> {
    // NOTE: futures 0.3 `FutureExt::flatten`, the copy is taken on the first poll and `fut` is
    // held once, where an `async` body would hold it beside the scope it moved into.
    futures::future::lazy(move |_| {
        let mut scope = RequestScope::current();
        edit(&mut scope);
        SCOPE.scope(scope, fut)
    })
    .flatten()
}

/// What `read` reads of the running request's scope; `None` outside a
/// request.
pub(crate) fn read<R>(read: impl FnOnce(&RequestScope) -> R) -> Option<R> {
    SCOPE.try_with(read).ok()
}

/// The protocol adapter's record of the running request's caller; `None`
/// outside a request and for a request that set none.
#[must_use]
pub fn caller() -> Option<Arc<dyn Any + Send + Sync>> {
    read(|scope| scope.caller.clone()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A setter changes its one value for the future it runs, the others
    /// read as the scope around it holds them, and the scope around it reads
    /// as before once the future ends.
    #[tokio::test]
    async fn a_setter_changes_only_its_value_and_only_inside() {
        let outer = RequestScope::default()
            .with_caller(Arc::new(7_u32))
            .with_roles(vec!["CLINICIAN".to_owned()])
            .with_patient(Some(Uuid::from_u128(1)));
        run(outer, async {
            let inner = overriding(|scope| scope.roles = vec!["NURSE".to_owned()], async {
                let roles = read(|scope| scope.roles.clone());
                let patient = read(|scope| scope.patient).flatten();
                (roles, patient)
            })
            .await;
            assert_eq!(
                inner,
                (Some(vec!["NURSE".to_owned()]), Some(Uuid::from_u128(1)))
            );
            assert_eq!(
                read(|scope| scope.roles.clone()),
                Some(vec!["CLINICIAN".to_owned()])
            );
            let caller = caller().and_then(|caller| caller.downcast::<u32>().ok());
            assert_eq!(caller.as_deref(), Some(&7));
        })
        .await;
        assert!(read(|_| ()).is_none(), "no scope outside the request");
        assert!(caller().is_none());
    }

    /// A setter whose future is made outside a scope and run inside it
    /// starts from the scope it runs in.
    #[tokio::test]
    async fn a_setter_starts_from_the_scope_it_runs_in() {
        let inner = overriding(|scope| scope.patient = Some(Uuid::from_u128(2)), async {
            read(|scope| scope.roles.clone())
        });
        let roles = run(
            RequestScope::default().with_roles(vec!["CLINICIAN".to_owned()]),
            inner,
        )
        .await;
        assert_eq!(roles, Some(vec!["CLINICIAN".to_owned()]));
    }
}
