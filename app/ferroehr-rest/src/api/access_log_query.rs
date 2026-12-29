// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who reads the access log, for its AQL queries and the menu of a client
//! (#5130).
//!
//! The log serves the person's right to the information on each access (EHDS
//! Art 9(1) and (2), `docs/law/eu/ehds/text.html`) and its review (Annex II
//! 3.3). No openEHR spec governs who reads it: our own design.

use std::sync::Arc;

use ferroehr::access_log::view::{LogStanding, OwnLog};
use openehr_rm::draft::access_control::terminology::CallerKind;

use crate::extensions::access::authn::{Principal, current_principal};
use crate::extensions::access::authz::AuthzHandle;
use crate::extensions::access::authz::classify::OperationClass;
use crate::state::AppState;

/// The operation the log is read with: every query operation asks for the
/// same grant, the search of AQL data.
const LOG_READ: &str = "query_execute_adhoc_query";

/// What the current caller may read of the access log, whichever resource
/// names it: the subject of care and a representative read the subject view
/// of the EHR the evaluator's caller is confined to (the EHR of the patient
/// token's launch context, or of the subject the representation names,
/// #5446, #5532, #5614) and the entries that name their `PERSON`, any other
/// caller the admin class admits reads the full view, and any other caller is refused.
pub(crate) fn standing(state: &AppState) -> LogStanding {
    // NOTE: our own design, a server with authentication off is open, as the admin class is.
    let Some(principal) = current_principal() else {
        return LogStanding::Reviewer;
    };
    let caller = crate::extensions::access::caller::current_caller(state);
    if matches!(
        caller.kind,
        CallerKind::Subject | CallerKind::Representative
    ) {
        let person = own_person(caller.kind, &principal);
        return if caller.own_ehrs.is_empty() && person.is_none() {
            LogStanding::Refused
        } else {
            LogStanding::Person(Arc::new(OwnLog {
                ehrs: caller.own_ehrs,
                person,
                represented: caller.kind == CallerKind::Representative,
                launch_only: crate::extensions::access::caller::patient_grants_only(
                    Some(&principal),
                    LOG_READ,
                ),
            }))
        };
    }
    let authz = state.authz();
    let admitted = authz
        .as_deref()
        .and_then(AuthzHandle::rbac)
        .is_none_or(|rbac| rbac.admits(OperationClass::Admin, &principal.roles));
    if admitted {
        LogStanding::Reviewer
    } else {
        LogStanding::Refused
    }
}

/// The `PERSON` the log of a caller of `kind` is about: the one the login
/// binding bound a subject of care to as themself, or the one a
/// representative's stored representation names; `None` when neither names one
/// this CDR stores.
fn own_person(kind: CallerKind, principal: &Principal) -> Option<uuid::Uuid> {
    match kind {
        // NOTE: BASE `PARTY_REF.id`, a login may be bound to a party another repository keeps
        // under an id of its own form, which legitimately names no container here.
        CallerKind::Subject => principal.own.as_ref()?.id().parse().ok(),
        CallerKind::Representative => principal
            .represented
            .as_ref()?
            .portal
            .as_ref()
            .map(|portal| portal.subject),
        _ => None,
    }
}
