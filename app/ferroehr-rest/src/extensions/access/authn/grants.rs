// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The policy grants of every authenticated request: the caller's
//! capabilities resolved from this replica's copy of the grant rows, and the
//! request run inside them.
//!
//! A system client, and a verified external caller of a federation partner,
//! is resolved by the issuer of its token and its `client_id` to the `ACTOR`
//! carrying that client identifier, and a
//! caller the login binding bound to a party by that party; a Basic user bound
//! as the person themself or a representative has the `hold_scopes` grants of
//! that `PERSON` alone, and every other caller has none and reads nothing. The copy is read only when a
//! notification or a lost listener asks for it, so a request adds no
//! transaction, and the replica's refresher reads it on each notification for
//! the commits of every other request; a store that cannot answer is the
//! server's failure and answers `503`. The capabilities resolved for a caller
//! are kept until the copy moves or a term they read starts or ends
//! ([`LiveGrants::resolved`]). A request whose own commit changed a
//! grant reads the copy again before it answers, so the caller's next request
//! runs under the change. A Basic user holds the roles and scopes its
//! `hold_roles` and `hold_scopes` grants name, and the first administrator
//! `admin_role` and the product scope ([`basic`]), resolved before any gate
//! reads them, the admission of an external caller reads its federation
//! agreement from them ([`admit`]), and a check reads the rest through
//! [`Capabilities::current`]. No openEHR spec gives a capability an
//! authorization meaning: our own design.

use std::future::Future;
use std::sync::Arc;

use axum::response::Response;
use ferroehr::party_binding::grants::capabilities::{Actor, Capabilities};
use ferroehr::party_binding::grants::live::{LiveGrants, tracking};
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::request_scope::RequestScope;
use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::party::{Outcome, PartyRef};
use ferrohealth_smart::resource::{Access, Via};

use super::build::RoleIssuers;
use super::party::own::{self, record_person};
use super::{AuthError, AuthLayer, Authenticator, Principal, upper_cased};

/// The capabilities of the caller of `principal` under `grants`, after
/// reading the grant rows when this replica's copy is stale; a caller bound
/// to its `PERSON` acts for the provider the `deployment` names for it.
///
/// A Basic user whose `PERSON` is the person themself or a representative
/// ([`record_person`]) has its `hold_scopes` grants alone: no other operation,
/// no role and no care team of that `PERSON` counts. A token's scopes are its
/// own, so its caller has none here.
///
/// # Errors
/// [`AuthError::PartyUnavailable`] when the copy is stale and the party store
/// cannot answer.
pub(crate) async fn resolve(
    grants: &LiveGrants,
    principal: &Principal,
    deployment: Option<&super::party::Deployment>,
) -> Result<Arc<Capabilities>, AuthError> {
    let Some(caller) = principal.access.caller() else {
        return Ok(Arc::default());
    };
    // NOTE: the local party source names each party by its container's UUID,
    // so another id names no party of this store and no grant.
    let container = |party: &PartyRef| party.id().parse::<uuid::Uuid>().ok();
    let bound = caller
        .party()
        .and_then(Outcome::bound)
        .and_then(|bound| container(&bound.party));
    // NOTE: EHDS Art. 3 and Art. 4(2), our own design (#8555): the binding answers these two
    // `wrong_marker`, and a Basic user's scopes are the grants of its PERSON and nothing else.
    if caller.via() == Via::Basic
        && let Some(party) = record_person(caller).and_then(container)
    {
        confirmed(grants).await?;
        let held = grants.resolved(Actor::Party(party), None, jiff::Timestamp::now());
        return Ok(Arc::new(held.only(Operation::HoldScopes)));
    }
    let actor = match (caller.kind(), caller.issuer(), caller.client_id(), bound) {
        (
            CallerKind::System
            | CallerKind::ExternalPerson(_)
            | CallerKind::ExternalOrganisation(_),
            Some(issuer),
            Some(client_id),
            _,
        ) => Actor::Client { issuer, client_id },
        (_, _, _, Some(party)) => Actor::Party(party),
        _ => {
            // NOTE: our own design (#6851), a writing request confirms the copies its decision may
            // read whatever its caller holds, so its writes rest on a snapshot of the store.
            if ferroehr::party_binding::request::writing() {
                confirmed(grants).await?;
            }
            return Ok(Arc::default());
        }
    };
    confirmed(grants).await?;
    let provider = deployment.and_then(super::party::Deployment::provider_named);
    Ok(grants.resolved(actor, provider, jiff::Timestamp::now()))
}

/// The principal of `principal` under its capabilities `granted`: a Basic
/// user holding its granted roles and scopes ([`basic`]), and an external
/// caller admitted under its federation agreement ([`admit`]).
///
/// # Errors
/// The response refusing an external caller outside its agreement.
pub(super) fn bound(
    layer: &AuthLayer,
    principal: Principal,
    granted: &Capabilities,
    headers: &http::HeaderMap,
) -> Result<Principal, Box<Response>> {
    let mut principal = basic(principal, granted, &layer.authenticator.role_issuers);
    admit(layer, &mut principal, granted, headers)?;
    Ok(principal)
}

/// Admits the caller of `principal` under its capabilities `granted`
/// ([`super::declared::Declared::admit`]), so `principal` carries the
/// agreement an external caller was admitted under.
///
/// # Errors
/// The response refusing an external caller outside its agreement, recorded
/// as its failed authentication.
fn admit(
    layer: &AuthLayer,
    principal: &mut Principal,
    granted: &Capabilities,
    headers: &http::HeaderMap,
) -> Result<(), Box<Response>> {
    let auth = &layer.authenticator;
    let trust = layer.service.grants().federation();
    match auth
        .declared
        .admit(principal.access.clone(), granted, &trust)
    {
        Ok(admitted) => {
            principal.access = admitted;
            Ok(())
        }
        Err(AuthError::KindRefused { code, message, .. }) => {
            let refused = AuthError::KindRefused {
                code,
                message,
                principal: Some(Box::new(principal.clone())),
            };
            Err(Box::new(super::refusal::refusal_of(
                auth, headers, &refused,
            )))
        }
        Err(e) => Err(Box::new(super::refusal::refusal_of(auth, headers, &e))),
    }
}

/// Whether the caller of `granted` is a client whose `ACTOR` holds a grant of
/// `operation`, as a backend client's `query_system_wide` or the
/// DEMOGRAPHIC API's `access_demographic`: a grant to a party the login is
/// bound to is no client's.
pub(super) fn client_holds(granted: &Capabilities, operation: Operation) -> bool {
    granted.client().is_some() && granted.holds(operation)
}

/// Runs `request` in the request scope `scope` holding the caller's
/// capabilities `granted`, reads the grant rows again when its own commit
/// changed one, and carries `granted` on the response.
pub(super) async fn scoped<F: Future<Output = Response>>(
    grants: &LiveGrants,
    granted: Arc<Capabilities>,
    scope: RequestScope,
    request: F,
) -> Response {
    let scope = scope.with_capabilities(Arc::clone(&granted));
    let (mut resp, changed) = tracking(ferroehr::request_scope::run(scope, request)).await;
    if changed && let Err(error) = grants.refresh().await {
        // NOTE: no specification governs this: our own design; the commit
        // notified every replica, and a copy that could not be read is read
        // again on the next request.
        tracing::warn!(
            error = %ferroehr::error::ErrorChain::new(&error),
            "the policy grants could not be read after a grant change"
        );
    }
    resp.extensions_mut().insert(granted);
    resp
}

/// The principal of the Basic user `principal` holding the roles and scopes
/// its `hold_roles` and `hold_scopes` grants in `granted` name, and, for the
/// first administrator, `admin_role` and the product scope; any other
/// principal unchanged.
///
/// A role `issuers` holds privileged is never held through a grant: a
/// privileged role comes from a `role_issuers` token, the first
/// administrator or an operation of its own, under the grant ceiling. The
/// person themself and a representative hold no role of a grant
/// ([`own::roles`]) and only the `patient/` scopes of one ([`own::scopes`]),
/// which count as the ones of a trusted issuer's token do: the binding names
/// the record that a launch context names there.
pub(super) fn basic(
    principal: Principal,
    granted: &Capabilities,
    issuers: &RoleIssuers,
) -> Principal {
    let held = |operation: Operation| -> Vec<String> {
        granted
            .of(operation)
            .flat_map(|grant| grant.held().iter().cloned())
            .collect()
    };
    let Some(caller) = principal.access.caller().filter(|c| c.via() == Via::Basic) else {
        return principal;
    };
    let mut roles: Vec<String> = own::roles(caller, || {
        upper_cased(&held(Operation::HoldRoles))
            .into_iter()
            .filter(|role| !issuers.is_privileged(role))
            .collect()
    });
    let mut scopes = own::scopes(caller, held(Operation::HoldScopes));
    if let Some(admin) = issuers.first_admin(caller) {
        roles.push(admin.role.clone());
        scopes.push(admin.scope.clone());
    }
    if roles.is_empty() && scopes.is_empty() {
        return principal;
    }
    let mut honoured = principal.honoured;
    honoured.patient |= record_person(caller).is_some();
    let mut held = principal.roles.clone();
    for role in &roles {
        if !held.contains(role) {
            held.push(role.clone());
        }
    }
    let holding = caller
        .clone()
        .with_granted_scope(&scopes)
        .with_granted_roles(&roles);
    Principal::new(Access::Caller(Arc::new(holding)), held, honoured)
}

impl Authenticator {
    /// The roles the caller of `principal` holds, the ones of its `hold_roles`
    /// grants in `grants` among them ([`basic`]); `None` when the party store
    /// cannot answer.
    pub(crate) async fn roles_held(
        &self,
        grants: &LiveGrants,
        principal: &Principal,
    ) -> Option<Vec<String>> {
        let granted = resolve(grants, principal, None).await.ok()?;
        Some(basic(principal.clone(), &granted, &self.role_issuers).roles)
    }
}

/// Confirms the copies `grants` holds against the party store
/// ([`LiveGrants::confirm`]).
///
/// # Errors
/// [`AuthError::PartyUnavailable`] when the party store cannot answer.
async fn confirmed(grants: &LiveGrants) -> Result<(), AuthError> {
    grants.confirm().await.map_err(|error| {
        tracing::warn!(
            error = %ferroehr::error::ErrorChain::new(&error),
            "the policy grants could not be read"
        );
        AuthError::PartyUnavailable { retry_after: None }
    })
}
