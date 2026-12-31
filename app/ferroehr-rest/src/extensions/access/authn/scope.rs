// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The request scope of an admitted caller: the principal, its roles, its
//! binding record and the facilities its commits name, its committer, its
//! patient and its capabilities, published in the one task-local scope of
//! `ferroehr::request_scope` (#7138), so a commit names the caller and its
//! access record carries the same fields (EHDS Annex II 3.2(a) and (b),
//! `docs/law/eu/ehds/text.html`). The API's authentication layer runs its
//! callers in it, and so does a gate other than the API's, such as the SCIM
//! endpoint's. Carrying the scope across a gate other than the API's is our
//! own design.

use std::sync::{Arc, PoisonError};

use axum::response::Response;
use ferroehr::party_binding::grants::capabilities::Capabilities;
use ferroehr::party_binding::grants::live::LiveGrants;
use ferroehr::request_scope::RequestScope;
use ferroehr::system_log::access_context::FacilitySink;
use ferroehr::system_log::binding::BindingRecord;
use ferroehr::versioning::committer::CommitterIdentity;

use super::{Authenticator, Principal, grants, party, record};
use crate::extensions::access::pep::composition_reads;

/// What the request of an admitted caller runs under.
pub(super) struct Admitted {
    /// The caller.
    pub(super) principal: Arc<Principal>,
    /// The committer its commits record.
    pub(super) committer: CommitterIdentity,
    /// How it was bound.
    pub(super) binding: Option<BindingRecord>,
    /// The `PERSON` it is the patient of, when it is one.
    pub(super) patient: Option<uuid::Uuid>,
    /// Its capabilities.
    pub(super) granted: Arc<Capabilities>,
}

/// Runs `request` as the request of `admitted` in one request scope, a
/// patient of the scope around it kept when `admitted` names none, reads the
/// grant rows of `grants` again when its own commit changed one, and puts the
/// capabilities and the binding record, with the facilities its commits
/// named, on its response.
pub(super) async fn run<F>(grants: &LiveGrants, admitted: Admitted, request: F) -> Response
where
    F: Future<Output = Response>,
{
    let Admitted {
        principal,
        committer,
        binding,
        patient,
        granted,
    } = admitted;
    let sink: FacilitySink = Arc::default();
    let scope = RequestScope::default()
        .with_roles(principal.roles.clone())
        .with_composition_reads(composition_reads)
        .with_caller(principal)
        .with_binding(binding.clone())
        .with_facilities(Arc::clone(&sink))
        .with_committer(Some(committer))
        .with_patient(patient.or_else(ferroehr::party_binding::protect::patient_person));
    let mut resp = grants::scoped(grants, granted, scope, request).await;
    if let Some(mut binding) = binding {
        binding.facilities =
            std::mem::take(&mut *sink.lock().unwrap_or_else(PoisonError::into_inner));
        resp.extensions_mut().insert(binding);
    }
    resp
}

impl Authenticator {
    /// Runs `fut` as the request of `principal`, holding `capabilities`, of a
    /// gate other than the API's: under its committer and roles, recording
    /// the binding outcome and the principal on the response for the access
    /// record.
    pub(crate) async fn run_admitted<F>(
        &self,
        grants: &LiveGrants,
        capabilities: Arc<Capabilities>,
        principal: Arc<Principal>,
        fut: F,
    ) -> Response
    where
        F: Future<Output = Response>,
    {
        let unbound = Capabilities::default();
        let committer = party::committer_identity(&principal, &unbound, &self.local_issuer);
        let binding = record::of_request(&principal, &committer, &unbound, Some(self));
        // NOTE: our own design (#5762), a commit builds the caller's access record from the
        // request scope, so the caller is published there as the API's own layer does.
        let admitted = Admitted {
            principal: Arc::clone(&principal),
            committer,
            binding,
            patient: None,
            granted: capabilities,
        };
        let mut resp = run(grants, admitted, fut).await;
        resp.extensions_mut().insert(principal);
        resp
    }
}
