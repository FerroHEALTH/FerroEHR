// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_ACCESS` gate: the access evaluator at the request seam.
//!
//! `EHR_ACCESS` is a mandatory, versioned RM object and the openEHR
//! access-decision authority: "All access decisions to data in the EHR must be
//! made in accordance with the policies and rules in this object" (RM
//! `org.openehr.rm.ehr.ehr_access.adoc` §`EHR_ACCESS` Class). This gate is
//! therefore the foundational, always-on layer: every EHR carries an
//! `EHR_ACCESS`, and the `open` default keeps every flow working (BASE
//! `architecture_overview/master07-security.adoc` §Access Control).
//!
//! Before dispatch it judges, by the fixed decision procedure
//! (`ferroehr::access_eval`), the EHR an operation's path names, every EHR a
//! manifest export names (`enforce_each`), and each object the path names
//! when the verdict depends on the object. It alone holds a confined caller to
//! the EHR of its patient context: on the single EHR a query or an import
//! names outside its path, and on an operation that names no EHR (#5606). A restriction or an opt-out
//! answers `404`, as an unknown target does, with nothing in the body that
//! names it (EHDS Art. 8, third paragraph); every other refusal answers `403`
//! with its `refused-*` code. A query carries the same verdicts as a
//! condition of its one SQL statement, judged by the service only for a
//! statement that reads EHR data (#6110). The procedure and
//! its codes are our own design (#5487, #5513).

use std::sync::Arc;

use axum::response::{IntoResponse, Response};
use ferroehr::access_eval::condition::{RequestAccess, current};
use ferroehr::access_eval::procedure::{Outcome, Verdict};
use ferroehr::access_eval::scope::Item;
use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Missing;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::ehr::composition_read::JudgedRead;
use ferroehr::service::response::RawServiceResponse;
use ferroehr::system_log::event::ObjectClass;
use openehr_its::rest::runtime::ApiError;
use openehr_rm::draft::access_control::terminology::{CallerKind, Refusal, Term as _};
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use uuid::Uuid;

use crate::api::RequestParts;
use crate::api::operation::{Verb, operation};
use crate::extensions::access::authn::{Principal, attested, current_principal};
use crate::overview::error::RestError;
use crate::overview::params::query_param;
use crate::overview::problem::Detail;
use crate::state::AppState;

/// The path parameters that name a versioned object, alone or as the head of
/// an `OBJECT_VERSION_ID`.
const OBJECT_PARAMS: [&str; 3] = ["versioned_object_uid", "uid_based_id", "version_uid"];

/// Enforce the access evaluator for an EHR-scoped request of `op`, after
/// authentication and before dispatch. `Err(response)` short-circuits with
/// the `404` of an absent target, the `403` of a refusal, the `503` of a
/// settings store that cannot answer, or the fail-closed `500` of settings
/// that do not read; `Ok(())` lets the request proceed. A request outside
/// the evaluator (the controller's own operations) and a route naming no EHR
/// proceed.
pub(crate) async fn enforce(
    state: &AppState,
    op: &str,
    parts: &RequestParts,
) -> Result<(), Box<Response>> {
    let Some(access) = current() else {
        return Ok(());
    };
    let principal = current_principal();
    let Some(raw) = parts.path.get("ehr_id") else {
        return enforce_unnamed(state, &access, op, parts, principal.as_ref()).await;
    };
    let Ok(ehr_id) = Uuid::parse_str(raw).map(EhrId) else {
        // A malformed ehr_id is not ours to reject: the dispatch returns 400/404.
        return Ok(());
    };
    let verdict = state
        .backend()
        .ehr_verdict(&access, ehr_id)
        .await
        .map_err(|e| Box::new(unavailable(principal.as_ref(), e)))?;
    // NOTE: our own design (#5773), a COMPOSITION read judges the object it names on its
    // own row, before anything of the version leaves the server ([`admit_read`]).
    if defers(ehr_id, op, parts, &verdict) {
        return Ok(());
    }
    // NOTE: our own design (#5627), a datum the path names is judged before any step about
    // its EHR alone, so the first step that refuses that datum answers.
    let objects = named_objects(parts);
    let judged = !objects.is_empty()
        && verdict.item_dependent()
        && enforce_objects(state, op, principal.as_ref(), &objects).await?;
    if !judged
        && !written_at_commit(op, &verdict)
        && let Some(refusal) =
            refusal_of(state, &access, op, principal.as_ref(), ehr_id, &verdict).await?
    {
        return Err(Box::new(refusal));
    }
    record_overrides(state, &[ehr_id]).await
}

/// The operation that judges the object it names on its read's own row, in
/// the one statement that reads the version (#5773).
const JUDGED_ON_READ: &str = "composition_get";

/// Refuses a request narrowed to episodes of care, by its SMART on openEHR
/// launch, that names one no live care relationship of the caller names,
/// `400` as `caseload_episodes` refuses it (draft ITS-REST page, Queries and
/// the Caseload).
///
/// # Errors
/// The `400`, and a `503` when the care copy cannot be read.
pub(crate) async fn enforce_launch() -> Result<(), Box<Response>> {
    let Some(access) = current().filter(|access| access.narrowed()) else {
        return Ok(());
    };
    let principal = current_principal();
    match access.narrowed_held().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Box::new(
            RestError::from(ApiError::BadRequest(
                "episodeId: an episode no live care relationship of the caller names".to_owned(),
            ))
            .into_response(),
        )),
        Err(error) => Err(Box::new(unavailable(principal.as_ref(), error.into()))),
    }
}

/// What a read that judges its own row is judged under: the request's access,
/// and the EHR its path names with that EHR's verdict.
#[derive(Debug)]
pub(crate) struct Deferred {
    /// The request's access.
    pub(crate) access: Arc<RequestAccess>,
    ehr_id: EhrId,
    verdict: Arc<Verdict>,
}

/// Whether `op` judges the object `parts` names on its read's own row under
/// `verdict`, the verdict of the EHR its path names: a COMPOSITION read by its
/// version or its latest, whose answer depends on the object, outside an
/// EHDS Art. 3(3) delay on that EHR, which answers before the read.
fn defers(ehr_id: EhrId, op: &str, parts: &RequestParts, verdict: &Verdict) -> bool {
    op == JUDGED_ON_READ
        && verdict.item_dependent()
        && matches!(
            query_param(parts.query.as_deref(), "version_at_time"),
            Ok(None)
        )
        && !ferroehr::system_log::access_context::access_delay_enforced_on(ehr_id)
        && !named_objects(parts).is_empty()
}

/// The judgement [`enforce`] left to the read of `op`, `None` when it judged
/// the request itself.
///
/// # Errors
/// The `503` or fail-closed `500` of a settings store that cannot answer.
pub(crate) async fn deferred(
    state: &AppState,
    op: &str,
    parts: &RequestParts,
) -> Result<Option<Deferred>, Box<Response>> {
    if op != JUDGED_ON_READ {
        return Ok(None);
    }
    let Some(access) = current() else {
        return Ok(None);
    };
    let Some(ehr_id) = parts
        .path
        .get("ehr_id")
        .and_then(|raw| Uuid::parse_str(raw).ok())
        .map(EhrId)
    else {
        return Ok(None);
    };
    let verdict = state
        .backend()
        .ehr_verdict(&access, ehr_id)
        .await
        .map_err(|e| Box::new(unavailable(current_principal().as_ref(), e)))?;
    Ok(defers(ehr_id, op, parts, &verdict).then_some(Deferred {
        access,
        ehr_id,
        verdict,
    }))
}

/// The answer to a read of `op` that judged its own row (`read`) under
/// `deferred`, the object named `raw`: the `404` of an object that reads as
/// absent, the `403` of one refused, the refusal of the EHR alone when the
/// store holds no such object, else the read's own answer, each as
/// [`enforce`] answers it before a dispatch.
///
/// # Errors
/// The refusal response, or the `503` or fail-closed `500` of a store that
/// cannot answer.
pub(crate) async fn admit_read(
    state: &AppState,
    op: &str,
    deferred: &Deferred,
    raw: &str,
    read: JudgedRead,
) -> Result<Result<RawServiceResponse, ServiceError>, Box<Response>> {
    let principal = current_principal();
    let principal = principal.as_ref();
    let answer = match read {
        JudgedRead::Unjudged(error) => return Err(Box::new(unavailable(principal, error))),
        JudgedRead::Absent => {
            return Err(Box::new(recorded(object_not_found(op, raw), principal)));
        }
        JudgedRead::Refused { ehr_id, code } => {
            let grounds = deferred.access.refusal_grounds(Some(ehr_id));
            return Err(Box::new(forbidden(principal, code, &grounds)));
        }
        JudgedRead::Unheld(missing) => {
            let ehr_wide = refusal_of(
                state,
                &deferred.access,
                op,
                principal,
                deferred.ehr_id,
                &deferred.verdict,
            )
            .await?;
            if let Some(refusal) = ehr_wide {
                return Err(Box::new(refusal));
            }
            Err(missing)
        }
        JudgedRead::Admitted(read) => read,
    };
    record_overrides(state, &[deferred.ehr_id]).await?;
    Ok(answer)
}

/// How an operation whose path names no EHR addresses one.
#[derive(Debug, PartialEq, Eq)]
enum Addressed {
    /// The operation reaches no EHR's data, or the evaluator judges each EHR
    /// its dispatch reaches.
    Elsewhere,
    /// The operation names its EHRs in its body, each judged before any is
    /// read ([`enforce_each`]).
    Body,
    /// The single EHR a query or an import names outside its path, raw, if
    /// any (ITS-REST `query/Request.md` §About the `ehr_id` parameter).
    Scope(Option<String>),
    /// The operation reaches EHR data and names no EHR: an EHR create, and a
    /// cohort query, whose body names a population.
    None,
}

/// Whether `op` runs a query.
fn searches(op: &str) -> bool {
    operation(op).is_some_and(|row| row.verb == Verb::Search && row.audit == ObjectClass::Query)
}

/// How `op` addresses an EHR when its path names none.
///
/// # Errors
/// The `400` of an `ehr_id` parameter given more than once, which names no one
/// EHR.
fn addressed(op: &str, parts: &RequestParts) -> Result<Addressed, ApiError> {
    let query_scope = || query_param(parts.query.as_deref(), "ehr_id");
    Ok(match op {
        // NOTE: our own design, no openEHR spec governs a cohort query: its body selects the
        // population it runs over.
        COHORT => Addressed::None,
        _ if searches(op) => Addressed::Scope(query_scope()?.or_else(|| {
            parts
                .headers
                .get("openehr-ehr-id")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        })),
        "message_import_ehr" => Addressed::Scope(query_scope()?),
        "message_export_ehr_extracts" => Addressed::Body,
        "ehr_create" => Addressed::None,
        // NOTE: our own design (#6106), a lookup by subject judges the EHR it finds, which
        // answers as absent to a confined caller unless it is that caller's own.
        _ => Addressed::Elsewhere,
    })
}

/// Enforce the evaluator on a request of `op` whose path names no EHR: a
/// confined caller is judged on the single EHR its query or import names, and
/// refused `refused-not-subject` (`refused-not-represented` for a
/// representative) when it names none (step 0), or `400` when what it names is
/// no EHR id; every other caller is judged
/// on each EHR the dispatch reaches.
async fn enforce_unnamed(
    state: &AppState,
    access: &RequestAccess,
    op: &str,
    parts: &RequestParts,
    principal: Option<&Arc<Principal>>,
) -> Result<(), Box<Response>> {
    if !access.caller().confined() {
        return Ok(());
    }
    let addressed =
        addressed(op, parts).map_err(|e| Box::new(RestError::from(e).into_response()))?;
    let scope = match addressed {
        Addressed::Elsewhere | Addressed::Body => return Ok(()),
        Addressed::Scope(scope) => scope,
        Addressed::None => None,
    };
    let Some(raw) = scope else {
        // NOTE: our own design, EHDS Art. 9(2), a person with no EHR here has none to name and
        // reads who was served their data, so the query itself decides, over the log alone.
        if searches(op) && op != COHORT && knows_the_person_alone(access, principal) {
            return Ok(());
        }
        return match access.judge_unnamed() {
            Outcome::Admit => Ok(()),
            Outcome::Absent(code) | Outcome::Refused(code) => Err(Box::new(forbidden(
                principal,
                code,
                &access.refusal_grounds(None),
            ))),
        };
    };
    // NOTE: our own design, a confined caller goes no further on a scope that names no EHR,
    // whatever the dispatch makes of it; the answer is the dispatch's own.
    let Ok(ehr_id) = Uuid::parse_str(&raw).map(EhrId) else {
        let error = ApiError::BadRequest(format!("invalid ehr_id `{raw}`"));
        return Err(Box::new(RestError::from(error).into_response()));
    };
    let verdict = state
        .backend()
        .ehr_verdict(access, ehr_id)
        .await
        .map_err(|e| Box::new(unavailable(principal, e)))?;
    match refusal_of(state, access, op, principal, ehr_id, &verdict).await? {
        Some(refusal) => Err(Box::new(refusal)),
        None => Ok(()),
    }
}

/// The query over a population its body selects: it names no EHR, and its
/// statement does not carry the mark of [`log_alone`], so a confined caller is
/// refused before it runs.
const COHORT: &str = "query_execute_cohort";

/// Whether the caller of `access` is a person bound to a `PERSON` as
/// themself, with no EHR of a launch context: an app with one names it.
fn knows_the_person_alone(access: &RequestAccess, principal: Option<&Arc<Principal>>) -> bool {
    let caller = access.caller();
    caller.kind == CallerKind::Subject
        && caller.own_ehrs.is_empty()
        && principal.is_some_and(|principal| principal.own.is_some())
}

/// Whether the running query request, `parts`, passed [`enforce`] for the
/// access log alone: its caller is a person known by their `PERSON` alone and
/// it names no EHR, so the query service refuses it any other data.
pub(crate) fn log_alone(parts: &RequestParts) -> bool {
    current().is_some_and(|access| {
        knows_the_person_alone(&access, current_principal().as_ref())
            && matches!(
                addressed("query_execute_adhoc_query", parts),
                Ok(Addressed::Scope(None))
            )
    })
}

/// Judge each object `objects` names by the verdict of its own EHR: the
/// `404` of an object that reads as absent, the `403` of one refused.
/// `Ok(true)` when the store holds one of them; an object it does not hold
/// is the dispatch's to answer.
async fn enforce_objects(
    state: &AppState,
    op: &str,
    principal: Option<&Arc<Principal>>,
    objects: &[(&str, VoId)],
) -> Result<bool, Box<Response>> {
    let Some(access) = current() else {
        return Ok(false);
    };
    let backend = state.backend();
    let ids: Vec<VoId> = objects.iter().map(|(_, vo_id)| *vo_id).collect();
    let fault = |e: ServiceError| Box::new(unavailable(principal, e));
    let facts = backend.object_access_facts(&ids).await.map_err(fault)?;
    let mut held_any = false;
    for held in &facts {
        let Some(ehr_id) = held.ehr_id else {
            continue;
        };
        held_any = true;
        let verdict = backend
            .ehr_verdict_at(&access, ehr_id, &held.revision)
            .await
            .map_err(fault)?;
        let raw = objects
            .iter()
            .find(|(_, vo_id)| *vo_id == held.vo_id)
            .map_or("", |(raw, _)| raw);
        match access.note(ehr_id, &verdict, &held.item()) {
            Outcome::Admit => {}
            Outcome::Absent(_) => {
                return Err(Box::new(recorded(object_not_found(op, raw), principal)));
            }
            Outcome::Refused(code) => {
                let grounds = access.refusal_grounds(Some(ehr_id));
                return Err(Box::new(forbidden(principal, code, &grounds)));
            }
        }
    }
    Ok(held_any)
}

/// Enforce the evaluator on every EHR an operation names in its body, such as
/// the manifest of `POST /message/export`, before any of their content is
/// read: the first EHR the caller may not reach refuses the whole operation
/// with the `404`, `403`, `503` or fail-closed `500` its path route would
/// answer, and an opt-out an emergency lifts is recorded for each EHR.
pub(crate) async fn enforce_each(
    state: &AppState,
    op: &str,
    ehr_ids: &[EhrId],
) -> Result<(), Box<Response>> {
    let Some(access) = current() else {
        return Ok(());
    };
    let principal = current_principal();
    for ehr_id in ehr_ids {
        let verdict = state
            .backend()
            .ehr_verdict(&access, *ehr_id)
            .await
            .map_err(|e| Box::new(unavailable(principal.as_ref(), e)))?;
        if let Some(refusal) =
            refusal_of(state, &access, op, principal.as_ref(), *ehr_id, &verdict).await?
        {
            return Err(Box::new(refusal));
        }
    }
    record_overrides(state, ehr_ids).await
}

/// The refusal an EHR-wide `verdict` answers for `ehr_id`, noted for the
/// access record of the request; `None` when it admits some data, which the
/// reads then judge one by one.
///
/// An EHR the store does not hold answers the `404` of an unknown EHR before
/// any step refuses, for every caller under every disposition, so a
/// restriction's `404` is never told apart from it (EHDS Art. 8). Existence
/// is read only when the verdict refuses (#5623).
async fn refusal_of(
    state: &AppState,
    access: &RequestAccess,
    op: &str,
    principal: Option<&Arc<Principal>>,
    ehr_id: EhrId,
    verdict: &Verdict,
) -> Result<Option<Response>, Box<Response>> {
    if verdict.item_dependent() && verdict.admits_any() {
        return Ok(None);
    }
    if verdict.outcome(&Item::Ehr) == Outcome::Admit {
        return Ok(None);
    }
    let held = state
        .backend()
        .ehr_held(ehr_id)
        .await
        .map_err(|e| Box::new(unavailable(principal, e)))?;
    if !held {
        return Ok(Some(recorded(ehr_not_found(op, ehr_id), principal)));
    }
    Ok(match access.note(ehr_id, verdict, &Item::Ehr) {
        Outcome::Admit => None,
        Outcome::Absent(_) => Some(recorded(ehr_not_found(op, ehr_id), principal)),
        Outcome::Refused(code) => Some(forbidden(
            principal,
            code,
            &access.refusal_grounds(Some(ehr_id)),
        )),
    })
}

/// Whether `op`, a write into the EHR its path names, is refused under
/// `verdict` only for a datum: its commit judges the version it writes
/// (`ferroehr::versioning::restriction`), so no step about the EHR alone
/// decides first, while an EHR that reads as absent is refused at once.
fn written_at_commit(op: &str, verdict: &Verdict) -> bool {
    // NOTE: our own design (#5627), the first step that refuses the written datum answers.
    operation(op).is_some_and(|row| matches!(row.verb, Verb::Create | Verb::Update))
        && verdict.item_dependent()
        && matches!(verdict.outcome(&Item::Ehr), Outcome::Refused(_))
}

/// Record the EHDS Art. 10(2) override of each opt-out an emergency lifted
/// among `ehr_ids`.
async fn record_overrides(state: &AppState, ehr_ids: &[EhrId]) -> Result<(), Box<Response>> {
    state
        .backend()
        .record_access_opt_out_overrides(ehr_ids)
        .await
        .map_err(|error| Box::new(RestError::from(error).into_response()))
}

/// The versioned objects the request path names, each with the raw parameter
/// that named it; a parameter that is no UUID names none.
pub(crate) fn named_objects(parts: &RequestParts) -> Vec<(&str, VoId)> {
    OBJECT_PARAMS
        .iter()
        .filter_map(|param| parts.path.get(*param))
        .filter_map(|raw| {
            VoId::from_uid_head(raw)
                .ok()
                .map(|vo_id| (raw.as_str(), vo_id))
        })
        .collect()
}

/// Whether `op` reads the `EHR_ACCESS` extension routes
/// (`crate::api::ehr::ehr_access`).
fn reads_ehr_access(op: &str) -> bool {
    op.starts_with("ehr_access_get") || op.starts_with("versioned_ehr_access")
}

/// `resp`, the `404` of data that read as absent, carrying the principal so
/// the access record names the refused access, whose response says nothing
/// (EHDS Art. 8, `ferroehr::access_eval::record::stamp`).
fn recorded(mut resp: Response, principal: Option<&Arc<Principal>>) -> Response {
    if let Some(principal) = principal {
        resp.extensions_mut().insert(Arc::clone(principal));
    }
    resp
}

/// The `404` an unknown EHR answers for `op`, worded as the dispatch words it.
fn ehr_not_found(op: &str, ehr_id: EhrId) -> Response {
    let message = if op.contains("ehr_status") {
        format!("EHR_STATUS for EHR {ehr_id}")
    } else if reads_ehr_access(op) {
        format!("EHR_ACCESS for EHR {ehr_id}")
    } else {
        format!("EHR {ehr_id}")
    };
    not_found(Missing::Ehr, message)
}

/// The `404` an unknown versioned object of `op`'s kind answers.
pub(crate) fn object_not_found(op: &str, raw: &str) -> Response {
    if op.contains("composition") {
        not_found(Missing::Composition, format!("COMPOSITION {raw}"))
    } else if op.contains("ehr_status") {
        not_found(Missing::VersionedObject, format!("EHR_STATUS {raw}"))
    } else if op.contains("directory") || op.contains("folder") {
        not_found(Missing::VersionedObject, format!("DIRECTORY {raw}"))
    } else {
        not_found(Missing::VersionedObject, format!("versioned object {raw}"))
    }
}

/// A `404` carrying `missing` and `message`, built the way the dispatchers
/// build theirs.
fn not_found(missing: Missing, message: String) -> Response {
    RestError::from(ServiceError::not_found(missing, message)).into_response()
}

/// The `503` of a settings store that cannot answer or of an access state
/// being refreshed, and the fail-closed `500` of settings that cannot be read.
fn unavailable(principal: Option<&Arc<Principal>>, error: ServiceError) -> Response {
    let mut resp = match error {
        busy @ (ServiceError::Overloaded(_) | ServiceError::AccessRefreshing(_)) => {
            RestError::from(busy).into_response()
        }
        other => {
            return server_error(
                principal,
                &format!("EHR_ACCESS settings unavailable: {other}"),
            );
        }
    };
    if let Some(principal) = principal {
        resp.extensions_mut().insert(Arc::clone(principal));
    }
    resp
}

/// The `403` of a refusal under `code`, naming the code in `detail` and in the
/// `refusal` member, and the `legal_grounds` the refusing controller rules
/// name, carrying the principal so the ATNA layer records the deny (ITS-REST
/// `401`/`403` discipline).
fn forbidden(
    principal: Option<&Arc<Principal>>,
    code: Refusal,
    grounds: &[DvCodedText],
) -> Response {
    // NOTE: our own design (#8857), such a caller has a number and nothing else to go by, so
    // they are told why the care they attest gives them no record.
    let shared = matches!(code, Refusal::NoCareRelationship | Refusal::PolicyDenied)
        && attested::shares_its_number();
    let told = if shared {
        tracing::warn!(
            reason = "refused-patient-number-shared",
            "an attested caller holds no care relationship by a number of more than one patient"
        );
        format!("{}; {}", reason(code), attested::SHARED_NUMBER)
    } else {
        reason(code).to_owned()
    };
    let refused = RestError::from(ApiError::Forbidden(format!(
        "access denied: {}: {told}",
        code.code()
    )));
    let mut resp = Detail::of_refusal(code, grounds)
        .into_iter()
        .fold(refused, RestError::with_detail)
        .into_response();
    if let Some(principal) = principal {
        resp.extensions_mut().insert(Arc::clone(principal));
    }
    resp
}

/// What a refusal under `code` means, in the words of the decision procedure.
const fn reason(code: Refusal) -> &'static str {
    match code {
        Refusal::ConsentDenied => "a directive of the subject denies this access",
        Refusal::PolicyDenied => "a rule of the controller's access policy denies this access",
        Refusal::Sensitivity => "the data carry a sensitivity the caller is not cleared for",
        Refusal::Confidentiality => {
            "the data's confidentiality is one the caller is not cleared for"
        }
        Refusal::NoCareRelationship => {
            "the access policy requires a care relationship to the subject and the caller has none"
        }
        // NOTE: draft access control decision procedure, Refusals, a shown
        // refused-outside-episode carries none of the datum's episodes.
        Refusal::OutsideEpisode => "the data lie outside the episodes of care this access reaches",
        Refusal::PurposeMissing => "the access policy requires a declared purpose of use",
        Refusal::ReasonMissing => {
            "the access rests on a justification of the access policy and states no reason"
        }
        Refusal::ConsentRequired => "the EHR needs consent and no permit directive applies",
        Refusal::NotSubject => "the caller's patient context names another EHR",
        Refusal::NotRepresented => "the caller represents the subject of another EHR",
        Refusal::ConsentReferenceMissing => {
            "the caller's agreement conditions this read on a consent decision it names no \
             reference to"
        }
        // NOTE: draft access control decision procedure, Refusals, a shown refused-excluded
        // carries neither the exclusion nor its reason.
        Refusal::Excluded => "the controller keeps the caller from this record",
        Refusal::Conflict => {
            "the caller is the subject, or is related to the subject, and no conflict rule of the \
             access policy allows it"
        }
        Refusal::OptOut | Refusal::Restricted => "the data cannot be read",
    }
}

/// A `500` (fail-closed) when the settings cannot be read: an access decision
/// must never proceed on unknown policy.
fn server_error(principal: Option<&Arc<Principal>>, detail: &str) -> Response {
    let mut resp = RestError::from(crate::overview::error::internal_fault(
        "read the EHR access-control settings",
        &detail,
    ))
    .into_response();
    if let Some(principal) = principal {
        resp.extensions_mut().insert(Arc::clone(principal));
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings store that cannot answer and an access state being
    /// refreshed are `503`, and settings that do not read are `500` (#6527).
    #[test]
    fn an_unanswering_store_is_503_and_unreadable_settings_500() {
        let overloaded = ServiceError::overloaded(
            "the EHR access settings could not be read",
            std::io::Error::other("no connection"),
        );
        assert_eq!(
            unavailable(None, overloaded).status(),
            http::StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            unavailable(None, ServiceError::access_refreshing()).status(),
            http::StatusCode::SERVICE_UNAVAILABLE
        );
        let unreadable = ServiceError::internal("settings", std::io::Error::other("bogus"));
        assert_eq!(
            unavailable(None, unreadable).status(),
            http::StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    /// Every visible refusal answers `403`.
    #[test]
    fn a_visible_refusal_is_403() {
        for code in [
            Refusal::ConsentDenied,
            Refusal::PolicyDenied,
            Refusal::Sensitivity,
            Refusal::Confidentiality,
            Refusal::NoCareRelationship,
            Refusal::PurposeMissing,
            Refusal::ReasonMissing,
            Refusal::ConsentRequired,
            Refusal::NotSubject,
            Refusal::NotRepresented,
            Refusal::ConsentReferenceMissing,
            Refusal::Excluded,
            Refusal::Conflict,
        ] {
            assert!(!code.is_invisible());
            assert_eq!(
                forbidden(None, code, &[]).status(),
                http::StatusCode::FORBIDDEN
            );
        }
    }
}
