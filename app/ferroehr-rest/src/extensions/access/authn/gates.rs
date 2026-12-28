// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gates the authentication middleware runs over an authenticated
//! caller before the handler: RBAC, then the SMART on openEHR requirement of
//! the matched route, and the response of a patient-data request whose
//! assurance is too low. Role semantics are our own design; the SMART grammar is
//! the ITS-REST SMART on openEHR draft (`crate::smart::routes`).

use std::sync::Arc;

use axum::extract::{MatchedPath, OriginalUri, Request};
use axum::response::{IntoResponse, Response};
use ferroehr::party_binding::grants::capabilities::Capabilities;
use ferroehr::party_binding::grants::operation::Operation;
use ferrohealth_smart::guard::Requirement;
use http::header;
use openehr_its::rest::runtime::ApiError;

use crate::extensions::access::authz::AuthzHandle;
use crate::extensions::access::authz::classify::OperationClass;
use crate::extensions::access::authz::roles::RbacDecision;
use crate::overview::error::RestError;
use crate::smart::routes::Need;

use ferroehr::system_log::event::ActorAuthentication;

use super::assurance::{PatientDataGate, PatientDataRefusal};
use super::refusal::count_auth_failure;
use super::{AuthError, AuthLayer, AuthMethod, Authenticator, FreshAuthentication, Principal};
use ferroehr::telemetry::stage::{self, Stage};

/// Runs the RBAC gate over an authenticated caller: the matched operation's
/// class against the caller's roles, then the read-only restriction.
///
/// A token whose SMART resource scopes are all `system/` passes the clinical
/// class without a role, since its scopes decide ([`smart_refusal`]). So does
/// the record's person and whoever represents them (EHDS Art. 3 and 4(2)),
/// whom the access evaluator confines to the one EHR
/// ([`crate::extensions::access::delay::acts_for_the_person`],
/// [`crate::extensions::access::caller::bound_person_alone`]), but for a write
/// of a shared definition, which is no part of a record. The read-only
/// role is refused every write. Both denials are a `403` attributed to the
/// caller; it runs before the handler, so it says nothing about a record or a
/// party the request names. No openEHR spec governs role semantics: our own design.
pub(super) fn rbac_refusal(
    layer: &AuthLayer,
    req: &Request,
    principal: &Principal,
) -> Option<Response> {
    let _stage = stage::enter(Stage::Access);
    let rbac = layer.authz.as_deref().and_then(AuthzHandle::rbac)?;
    let matched = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned());
    let class = rbac.class_for(req.method(), matched.as_deref());
    let backend = principal.method == AuthMethod::Bearer
        && principal
            .access
            .caller()
            .is_some_and(|caller| crate::smart::holds_only_system_scopes(&caller.openehr_scopes()));
    let writes_a_definition = || {
        matches!(
            layer.smart.need(req.method(), matched.as_deref(), route(req).1.path()),
            Need::Now(requirement) if crate::smart::routes::writes_a_definition(&requirement)
        )
    };
    let person = (crate::extensions::access::delay::acts_for_the_person(principal)
        || crate::extensions::access::caller::bound_person_alone(principal))
        && !writes_a_definition();
    let gated = if (backend || person) && class == OperationClass::Clinical {
        RbacDecision::Allow
    } else {
        rbac.decide(class, &principal.roles)
    };
    let decision = match gated {
        RbacDecision::Deny(denial) => RbacDecision::Deny(denial),
        RbacDecision::Allow => {
            let is_write = rbac.is_write_for(req.method(), matched.as_deref());
            rbac.decide_readonly(is_write, &principal.roles)
        }
    };
    let RbacDecision::Deny(denial) = decision else {
        return None;
    };
    count_auth_failure(mechanism_label(principal.method), "403");
    let mut resp = denial.into_error(&principal.roles).into_response();
    resp.extensions_mut().insert(Arc::new(principal.clone()));
    Some(resp)
}

/// Checks the SMART on openEHR requirement of the matched route, after RBAC.
///
/// A requirement the caller's grants do not meet, or a `patient/` grant whose
/// target is not the EHR of the token's launch context, is a `403` with the
/// `insufficient_scope` challenge (RFC 6750 §3.1) that names no scope,
/// attributed to the caller. A composition operation is checked by the PEP once
/// its template is known. The DEMOGRAPHIC API admits a client whose `ACTOR`
/// the CDR grants `access_demographic` (`granted`), and otherwise needs the
/// product scope; the write of a standalone relationship also admits the
/// patient's own credential ([`writes_own_representation`]).
///
/// The API router is nested under the base path, so the request URI this layer
/// sees has the base stripped while the matched template carries it; the path
/// parameters are read from the original URI, which lines up with the template.
pub(super) fn smart_refusal(
    layer: &AuthLayer,
    req: &Request,
    principal: &Principal,
    granted: &Capabilities,
) -> Option<Response> {
    let _stage = stage::enter(Stage::Access);
    let (matched, uri) = route(req);
    let requirement = match layer.smart.need(req.method(), matched, uri.path()) {
        Need::Now(requirement) => requirement,
        Need::Demographic(_) | Need::Representation(_)
            if super::grants::client_holds(granted, Operation::AccessDemographic) =>
        {
            return None;
        }
        Need::Representation(_) if writes_own_representation(principal) => return None,
        Need::Demographic(product) | Need::Representation(product) => product,
        Need::Composition(_) => return None,
    };
    let reason = match crate::smart::routes::check(&requirement, principal) {
        Ok(()) => return None,
        Err(reason) => reason,
    };
    count_auth_failure(mechanism_label(principal.method), "403");
    tracing::debug!(reason, "a SMART on openEHR requirement was not met");
    let mut resp = RestError::from(ApiError::Forbidden(
        "the credential does not permit this request".to_owned(),
    ))
    .into_response();
    resp.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        layer
            .authenticator
            .challenge(Some(&AuthError::Forbidden(String::new()))),
    );
    resp.extensions_mut().insert(Arc::new(principal.clone()));
    Some(resp)
}

/// Whether the running request of `principal` reaches the parties of the
/// demographic store, as [`smart_refusal`] admits it to the DEMOGRAPHIC API: a
/// client the CDR grants `access_demographic`, or a caller who meets `product`.
pub(crate) fn reaches_parties(product: &Requirement, principal: &Principal) -> bool {
    super::grants::client_holds(&Capabilities::current(), Operation::AccessDemographic)
        || crate::smart::routes::check(product, principal).is_ok()
}

/// Whether `principal` is the patient themself on a credential naming the
/// EHR of their launch context: such a caller writes the standalone
/// representation of themselves that authorises a proxy, which the party
/// protection holds it to.
pub(super) fn writes_own_representation(principal: &Principal) -> bool {
    let portal = principal
        .represented
        .as_ref()
        .is_some_and(|represented| represented.portal.is_some());
    !portal && principal.access.ehr_id().is_some() && crate::smart::acts_as_person(principal)
}

/// The `PERSON` the patient of `principal` is, when the route of `req`
/// writes a standalone relationship and the patient writes it themself: the
/// subject of the EHR of their launch context, read through `layer`'s
/// service.
///
/// # Errors
/// [`AuthError::PartyUnavailable`] when the clinical store cannot answer.
pub(super) fn patient_person<'a>(
    layer: &'a AuthLayer,
    req: &Request,
    principal: &'a Principal,
) -> impl Future<Output = Result<Option<uuid::Uuid>, AuthError>> + Send + 'a {
    let (matched, uri) = route(req);
    let writes = matches!(
        layer.smart.need(req.method(), matched, uri.path()),
        Need::Representation(_)
    ) && writes_own_representation(principal);
    async move {
        let ehr = principal.access.ehr_id().map(str::parse::<uuid::Uuid>);
        let (true, Some(Ok(ehr))) = (writes, ehr) else {
            return Ok(None);
        };
        layer
            .service
            .ehr_subject_person(ferroehr::ids::EhrId(ehr))
            .await
            .map_err(|error| {
                tracing::warn!(
                    error = %ferroehr::error::ErrorChain::new(&error),
                    "the subject of the patient's EHR could not be read"
                );
                AuthError::PartyUnavailable { retry_after: None }
            })
    }
}

/// The route `req` matched, as its full template, and the URI it was sent
/// to, with the base path the nested API router strips.
pub(super) fn route(req: &Request) -> (Option<&str>, &http::Uri) {
    let matched = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let uri = req
        .extensions()
        .get::<OriginalUri>()
        .map_or_else(|| req.uri(), |original| &original.0);
    (matched, uri)
}

/// Builds the response for a patient-data request the gate refused, attributed
/// to the caller so the audit layer records who was refused and how they
/// authenticated.
///
/// An insufficient assurance level is a `401` carrying the RFC 9470 §3 step-up
/// challenge (`insufficient_user_authentication` with the accepted
/// `acr_values`).
pub(super) fn patient_data_refusal(
    gate: &PatientDataGate,
    principal: &Principal,
    refusal: PatientDataRefusal,
    actor: ActorAuthentication,
) -> Response {
    let mechanism = mechanism_label(principal.method);
    let mut resp = match refusal {
        PatientDataRefusal::InsufficientAssurance => {
            count_auth_failure(mechanism, "401");
            tracing::warn!(
                mechanism,
                reason = "insufficient_user_authentication",
                "patient-data request refused"
            );
            let mut resp = RestError::from(ApiError::Unauthorized(
                "patient data requires a higher authentication assurance level".to_owned(),
            ))
            .into_response();
            resp.headers_mut()
                .insert(header::WWW_AUTHENTICATE, gate.step_up_challenge());
            resp
        }
    };
    resp.extensions_mut().insert(Arc::new(principal.clone()));
    resp.extensions_mut().insert(actor);
    resp
}

/// The `mechanism` metric label for a known authenticated principal.
fn mechanism_label(method: AuthMethod) -> &'static str {
    match method {
        AuthMethod::Basic => "basic",
        AuthMethod::Bearer => "bearer",
    }
}

/// Response-extension marker of a `403` the SMART on openEHR requirement of a
/// COMPOSITION operation refused once its template was known
/// (`crate::extensions::access::pep`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScopeRefused;

/// Finishes the response of an admitted request: the login marker of a
/// `fresh` authentication, and the `insufficient_scope` challenge
/// (RFC 6750 §3.1) on a [`ScopeRefused`] response, as [`smart_refusal`] gives
/// a route's refusal.
pub(super) fn finish(auth: &Authenticator, resp: &mut Response, fresh: bool) {
    if fresh {
        resp.extensions_mut().insert(FreshAuthentication);
    }
    if resp.extensions().get::<ScopeRefused>().is_some()
        && !resp.headers().contains_key(header::WWW_AUTHENTICATE)
    {
        resp.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            auth.challenge(Some(&AuthError::Forbidden(String::new()))),
        );
    }
}
