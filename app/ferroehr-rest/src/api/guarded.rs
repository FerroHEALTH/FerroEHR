// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One guarded operation's run: the policy confirmed, the access decision,
//! the handler and the PEP checks (`super::guarded_dispatch`).
//!
//! Every operation's decision rests on policy copies a read of the request
//! confirmed (#6048, the exact-reads rule of #5891). An operation outside
//! [`confirms_after`] reads the policy revision before it is decided
//! ([`confirmed`]). An overlapped read confirms after it ran ([`after`]): its
//! own statements read the policy and definition revisions beside the rows
//! they judge, at one snapshot, and its answer leaves only when the revisions
//! pinned before it was decided hold them; otherwise that run is dropped
//! whole, with nothing recorded or counted, and the request runs once more
//! behind the up-front confirm (#6251). An `EHR_STATUS` or directory read, a
//! party read and an AQL query confirm after they ran the same way (#6320), as
//! do a template example and a stored query's read and list (#6837). A
//! COMPOSITION or CONTRIBUTION commit confirms after it was decided the same
//! way: its gate read returns the revisions, and a copy found behind them
//! refuses the write before anything is written, so the dropped run leaves
//! nothing; a run that reached its write is never run again (#6256). An EHR
//! create does the same on the gate read that finds its EHR absent (#6836). A party
//! write does the same on its party gate read (#6252). No
//! openEHR spec governs this: our own design.
//!
//! The run is written once for every operation: an operation's handler
//! reaches it as a pinned future of erased type ([`Handling`]), which takes
//! the request from [`Parked`] when first polled and makes the decision
//! itself where it does not overlap the handler, so the run, its task-local
//! scopes and the overlap compile once rather than once per operation
//! (#7786).

use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, PoisonError};

use axum::response::{IntoResponse, Response};
use ferroehr::access_eval::condition::RequestAccess;
use ferroehr::system_log::access_context::{self, AccessDelay};
use openehr_its::rest::runtime::ApiError;

use super::RequestParts;
use super::admin::outbox;
use crate::extensions::access::{admission, caller, delay, ehr_access, pep};
use crate::overview::error::RestError;
use crate::state::AppState;
use crate::system_log::served::AuditServedEhrs;

/// What an operation's handler future answers: the handler's answer, or the
/// decision's refusal where the handler decided first.
type Handled = Result<Result<Response, RestError>, Box<Response>>;

/// An operation's handler future with its type erased.
type Handling<'p, 'f> = Pin<&'p mut (dyn Future<Output = Handled> + Send + 'f)>;

/// The request an operation's handler takes when it is first polled, with
/// the delay it decides on first where the run asked it to.
pub(super) struct Parked(Mutex<Option<(RequestParts, Option<AccessDelay>)>>);

impl Parked {
    /// Parks `parts`, to be handled without a decision first.
    fn new(parts: RequestParts) -> Self {
        Self(Mutex::new(Some((parts, None))))
    }

    /// Takes the parked request, `None` once a handler took it.
    fn take(&self) -> Option<(RequestParts, Option<AccessDelay>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// A copy of the parked request, for a decision made beside the handler.
    fn parts(&self) -> Option<RequestParts> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|(parts, _)| parts.clone())
    }

    /// Has the handler decide on `delay` before it runs.
    fn decide_first(&self, delay: AccessDelay) {
        if let Some((_, first)) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            *first = Some(delay);
        }
    }
}

/// `handler` on the request `parked` holds, once it is first polled, behind
/// the decision where the run asked for it first.
///
/// The decision is made here rather than in the run so that its future and
/// the handler's, the two largest of a request, share one place in the
/// request's future (#7786).
async fn handle<H, F>(state: &AppState, op: &'static str, parked: &Parked, handler: &H) -> Handled
where
    H: Fn(AppState, RequestParts) -> F + Send + Sync,
    F: Future<Output = Result<Response, RestError>> + Send,
{
    let Some((parts, first)) = parked.take() else {
        return Ok(Err(RestError::from(ApiError::Internal(
            "a guarded handler found its request taken".to_owned(),
        ))));
    };
    if let Some(delay) = first {
        admit(state, op, &parts, delay).await?;
        state.backend().after_admission().await;
    }
    Ok(handler(state.clone(), parts).await)
}

/// `op` run behind the up-front confirm of the policy it reads: the
/// decision's and the handler's answer, its decisions counted.
pub(super) async fn confirmed<H, F>(
    state: &AppState,
    op: &'static str,
    parts: RequestParts,
    handler: &H,
) -> Response
where
    H: Fn(AppState, RequestParts) -> F + Send + Sync,
    F: Future<Output = Result<Response, RestError>> + Send,
{
    let parked = Parked::new(parts);
    let handling = pin!(handle(state, op, &parked, handler));
    confirmed_run(state, op, &parked, handling).await
}

/// [`confirmed`] on the handler's erased future.
async fn confirmed_run(
    state: &AppState,
    op: &'static str,
    parked: &Parked,
    handling: Handling<'_, '_>,
) -> Response {
    // NOTE: no specification governs operational policy: our own design; the request reads
    // the policy revision first in one indexed read, and the newest versions when it moved,
    // so a change decides this request whatever its notification's delay (#6251).
    if let Err(error) = refresh_policy(state, op).await {
        return RestError::from(error).into_response();
    }
    let (resp, access) = run(state, op, parked, handling).await;
    if let Some(access) = access {
        ferroehr::party_binding::request::defer(move || access.count_decisions());
    }
    resp
}

/// The commits that confirm their policy copies after they were decided:
/// each one's gate read returns the revisions before anything is written
/// (#6256, #6257, #6836), a party write's through the clinical door, or one
/// indexed read where the door is closed (#6252).
const COMMITS_AFTER: [&str; 28] = [
    "ehr_create",
    "ehr_create_with_id",
    "composition_create",
    "composition_update",
    "composition_delete",
    "contribution_create",
    "ehr_status_update",
    "directory_create",
    "directory_update",
    "directory_delete",
    "agent_create",
    "agent_update",
    "agent_delete",
    "group_create",
    "group_update",
    "group_delete",
    "organisation_create",
    "organisation_update",
    "organisation_delete",
    "person_create",
    "person_update",
    "person_delete",
    "role_create",
    "role_update",
    "role_delete",
    "party_relationship_create",
    "party_relationship_update",
    "party_relationship_delete",
];

/// The reads that confirm their policy copies after they ran: each one's
/// clinical statement selects the policy and definition revisions beside its
/// rows, the version read of an EHR object, the AQL statement of a query a
/// request judges and the page of an ITI-81 search where the audit store
/// shares the clinical database, and a party read's party statement selects
/// them through the clinical door where the two domains share a database
/// (#6320). A template example's existence read and a stored query's read or
/// list select them the same way (#6837), and so does a CONTRIBUTION read's one
/// statement; a list of no rows reads them in one indexed read, as before. A
/// page of the change feed selects them beside its events, before any is judged.
const READS_AFTER: [&str; 22] = [
    outbox::READ,
    "audit_event_search",
    "contribution_get",
    "definition_query_list",
    "definition_query_list_all",
    "definition_query_version_get",
    "definition_template_adl1.4_example_get",
    "person_get",
    "agent_get",
    "group_get",
    "organisation_get",
    "role_get",
    "ehr_status_get_at_time",
    "ehr_status_get_by_version_id",
    "directory_get_at_time",
    "directory_get_by_version_id",
    "query_execute_adhoc_query",
    "query_execute_adhoc_query_body",
    "query_execute_stored_query",
    "query_execute_stored_query_body",
    "query_execute_stored_query_version",
    "query_execute_stored_query_version_body",
];

/// Whether `op` confirms its policy copies after it was decided ([`after`]).
pub(super) fn confirms_after(op: &str) -> bool {
    admission::overlaps(op) || COMMITS_AFTER.contains(&op) || READS_AFTER.contains(&op)
}

/// The overlapped read or commit `op` run on the policy copies as they stand,
/// served only when the revisions they held as it began hold those its
/// statements read or once it reached its write; otherwise dropped unrecorded
/// and run once more by [`confirmed`], which never runs it again.
pub(super) async fn after<H, F>(
    state: &AppState,
    op: &'static str,
    parts: RequestParts,
    handler: &H,
) -> Response
where
    H: Fn(AppState, RequestParts) -> F + Send + Sync,
    F: Future<Output = Result<Response, RestError>> + Send,
{
    // NOTE: our own design (#7786), the first run's handler ends with this block, so the
    // request's future holds one handler future at a time rather than two.
    let first = {
        let parked = Parked::new(parts.clone());
        let handling = pin!(handle(state, op, &parked, handler));
        after_run(state, op, &parked, handling).await
    };
    match first {
        Some(resp) => resp,
        None => confirmed(state, op, parts, handler).await,
    }
}

/// [`after`] on the handler's erased future: its answer, or `None` when the
/// run is dropped and runs once more behind the up-front confirm.
async fn after_run(
    state: &AppState,
    op: &'static str,
    parked: &Parked,
    handling: Handling<'_, '_>,
) -> Option<Response> {
    // NOTE: our own design (#6251), the revisions are pinned before the run takes a policy
    // copy, so a copy another request refreshes meanwhile never vouches for this decision.
    let decided_on = state.backend().copies_revisions();
    let ((resp, access), seen) =
        ferroehr::policy_register::observed::scope(decided_on, run(state, op, parked, handling))
            .await;
    // NOTE: our own design (#6256), a run that reached its write is the request's answer; one
    // whose write judged on its copies alone found the store moved runs again (#7658).
    let held = if seen.wrote {
        Ok(true)
    } else if seen.again {
        Ok(false)
    } else {
        state.backend().policy_held(seen).await
    };
    match held {
        Ok(true) => {
            if let Some(access) = access {
                ferroehr::party_binding::request::defer(move || access.count_decisions());
            }
            Some(resp)
        }
        Ok(false) => {
            // NOTE: our own design (#6251), the run decided on a copy behind the store leaves
            // nothing: its answer, its evaluator and its uncounted decisions go unused.
            drop((resp, access));
            ferroehr::party_binding::request::defer(move || {
                ferroehr::telemetry::access_path::count_policy_rerun(op);
            });
            None
        }
        Err(error) => Some(RestError::from(error).into_response()),
    }
}

/// The decision and the handler of `op` on the policy copies as they stand,
/// with the request's evaluator, whose decisions are left uncounted.
async fn run(
    state: &AppState,
    op: &'static str,
    parked: &Parked,
    handling: Handling<'_, '_>,
) -> (Response, Option<Arc<RequestAccess>>) {
    // NOTE: EHDS Art. 3(3) (`docs/law/eu/ehds/text.html`), data a professional has not
    // released reads as absent to a patient-context request on a deployment that delays.
    let delay = delay::of(state, op);
    // NOTE: our own design (#5513), every operation but the controller's own is judged by
    // the access evaluator, which holds the EHDS Art. 8 restriction and Art. 10 opt-out.
    let access = match caller::request_access(state, op) {
        Ok(access) => access,
        Err(error) => return (RestError::from(error).into_response(), None),
    };
    let guarded = Box::pin(async move {
        // NOTE: our own design (#5959), the handler of an overlapped read starts its store read
        // while the decision is made, and the decision's refusal is the answer whenever it refuses.
        let handled = if admission::overlaps(op) {
            let Some(decided_on) = parked.parts() else {
                return RestError::from(ApiError::Internal(
                    "a guarded run found its request taken".to_owned(),
                ))
                .into_response();
            };
            // Boxed: the handler and the decision are each large, and a debug build's stack
            // overflows on the copies made while the overlap is built.
            let overlapped = admission::overlap(
                Box::pin(admit(state, op, &decided_on, delay)),
                Box::pin(handling),
            );
            match overlapped.await {
                Ok(handled) => handled,
                Err(deny) => Err(deny),
            }
        } else {
            parked.decide_first(delay);
            handling.await
        };
        match handled {
            Ok(resp) => {
                let resp = resp.unwrap_or_else(IntoResponse::into_response);
                let resp = pep::post_check(state, op, resp).await;
                if resp.extensions().get::<AuditServedEhrs>().is_none() {
                    return resp;
                }
                // Boxed, so a request that names no served EHR does not hold the room for it.
                Box::pin(record_served_overrides(state, resp)).await
            }
            Err(deny) => *deny,
        }
    });
    let delayed_guard = access_context::with_access_delay(delay, guarded);
    match access {
        Some(access) => {
            let mut resp = ferroehr::access_eval::condition::with_request_access_uncounted(
                Arc::clone(&access),
                delayed_guard,
            )
            .await;
            // NOTE: EHDS Annex II 3.2 (`docs/law/eu/ehds/text.html`), the access record names
            // the grounds of the decision, which the audit layer reads off the response.
            resp.extensions_mut().insert(Arc::clone(&access));
            (resp, Some(access))
        }
        None => (delayed_guard.await, None),
    }
}

/// `resp`, once the store holds the record of each opt-out an emergency
/// lifted among the EHRs it names as served (EHDS Art. 10(2)).
///
/// A record that cannot be written refuses the answer.
///
/// A query and a read of a party name here the EHRs they reached, which the
/// path of their request does not.
async fn record_served_overrides(state: &AppState, resp: Response) -> Response {
    let Some(served) = resp.extensions().get::<AuditServedEhrs>() else {
        return resp;
    };
    match state
        .backend()
        .record_served_overrides(served.served())
        .await
    {
        Ok(()) => resp,
        Err(error) => RestError::from(error).into_response(),
    }
}

/// The decision on `op` before its handler answers: the access evaluator,
/// the EHDS Art. 3(3) delay where `delay` holds, and the PEP pre-check, each
/// answering its refusal.
async fn admit(
    state: &AppState,
    op: &'static str,
    parts: &RequestParts,
    delay: AccessDelay,
) -> Result<(), Box<Response>> {
    ehr_access::enforce_launch().await?;
    ehr_access::enforce(state, op, parts).await?;
    // NOTE: EHDS Art. 3(3), a caller reading its own record by the party binding has the
    // delay held on that record, which the decision above found (#6108).
    let withheld = match delay {
        AccessDelay::Off => false,
        AccessDelay::Person => true,
        AccessDelay::Records => {
            access_context::access_delay_enforced()
                || parts
                    .path
                    .get("ehr_id")
                    .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
                    .is_some_and(|ehr| {
                        access_context::access_delay_enforced_on(ferroehr::ids::EhrId(ehr))
                    })
        }
    };
    if withheld {
        match delay::refuse_withheld(state, op, parts).await {
            Ok(Some(absent)) => return Err(Box::new(absent)),
            Ok(None) => {}
            Err(fault) => return Err(fault),
        }
    }
    pep::pre_check(state, op, parts).await.map_err(Box::new)
}

/// The operations of the admin group that consult a policy register: the hold
/// of the access delay and the retention period keyed on a category. The register routes read and
/// write the register store themselves, and the change feed is judged as any
/// read of EHR data is ([`copies_read`]).
const ADMIN_REGISTER_READERS: [&str; 2] = ["admin_delay_access", "admin_put_retention_policy"];

/// Bring the policy `op` reads up to date before it runs ([`copies_read`]).
async fn refresh_policy(state: &AppState, op: &str) -> Result<(), ferroehr::error::ServiceError> {
    let (registers, access_policy) = copies_read(op, state.config().api.admin);
    state
        .backend()
        .confirm_policy(registers, access_policy)
        .await
}

/// Whether `op` reads the policy registers before it runs, and whether it reads
/// the controller's access policy.
///
/// Every operation the access evaluator judges reads both: those outside the
/// admin group, and the change feed, which the admin toggle does not reach. Of
/// the others some consult a register, and none does while the admin group is
/// off (`admin` unset), which answers `405` before it touches the backend.
fn copies_read(op: &str, admin: bool) -> (bool, bool) {
    let judged = !op.starts_with("admin_") || op == outbox::READ;
    let registers = judged || (admin && ADMIN_REGISTER_READERS.contains(&op));
    (registers, judged)
}

#[cfg(test)]
mod tests {
    use super::{ADMIN_REGISTER_READERS, copies_read};
    use crate::api::admin::outbox;

    #[test]
    fn every_judged_operation_reads_both_copies_whatever_the_admin_toggle() {
        for admin in [true, false] {
            for op in [outbox::READ, "composition_get", "message_export_ehrs"] {
                assert_eq!(copies_read(op, admin), (true, true), "{op}, admin {admin}");
            }
            for op in ADMIN_REGISTER_READERS {
                assert_eq!(
                    copies_read(op, admin),
                    (admin, false),
                    "{op}, admin {admin}"
                );
            }
            for op in [outbox::ACK, "admin_ehr_delete"] {
                assert_eq!(copies_read(op, admin), (false, false), "{op}");
            }
        }
    }
}
