// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the caller's role and scopes reach (#8287), **our own extension**.
//!
//! `GET {extensions}/access/reach` answers, for the caller alone, which
//! surfaces of this server admit them and which templates the access policy
//! keeps them from writing, so a client offers no page and no form that always
//! ends in a refusal. It is read from the role gate, the token's scopes and
//! the controller's `ACCESS_POLICY`, never from a record: no answer here
//! depends on, or hints at, a restriction somebody placed (EHDS Art. 8). It
//! decides nothing either, since each request is judged as before. No openEHR
//! ITS-REST operation governs it.

use axum::response::Response;
use ferroehr::access_log::view::LogStanding;
use ferrohealth_smart::guard::Requirement;
use ferrohealth_smart::openehr::smart_scopes::{Permission, ResourceFamily};
use http::StatusCode;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{RequestParts, access_log_query, guarded_handler};
use crate::extensions::access::authn::{Principal, current_principal};
use crate::extensions::access::authz::AuthzHandle;
use crate::extensions::access::authz::classify::OperationClass;
use crate::extensions::access::caller::{bound_person_alone, represents_nobody_named};
use crate::extensions::access::delay::acts_for_the_person;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::smart::routes::{check, ehr_data, product_requirement, writes_a_definition};
use crate::state::AppState;

/// The reach route, mounted on the extension surface.
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(access_reach))
}

guarded_handler! {
    /// What the caller's role and scopes reach (`GET /access/reach`).
    ///
    /// **Our own extension, no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get,
        path = "/access/reach",
        tag = "audit",
        responses(
            (status = 200, description = "`records`: whether the caller's role and scopes \
                                          read clinical data at all. `administrator`: \
                                          whether they reach the ADMIN API. `access_log`: \
                                          whether they read an access log. `parties`: \
                                          whether they reach the DEMOGRAPHIC API. \
                                          `definitions`: whether they store templates and \
                                          archetypes. `barred_templates`: the stored \
                                          templates the access policy keeps them from \
                                          writing on every record. None depends on a \
                                          record, and each request is still judged.",
             body = serde_json::Value),
            (status = 401, description = "No valid credential.")
        )
    )]
    access_reach => |state, parts| async move { run(&state, &parts).await }
}

/// The answer.
#[derive(Debug, serde::Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each member is one independent answer about the caller, not a state"
)]
struct Reach {
    /// The role and the scopes read clinical data.
    records: bool,
    /// The ADMIN API admits the caller.
    administrator: bool,
    /// The caller reads an access log: every one, or their own record's.
    access_log: bool,
    /// The DEMOGRAPHIC API admits the caller.
    parties: bool,
    /// The caller stores templates and archetypes.
    definitions: bool,
    /// The templates the policy keeps the caller from writing.
    barred_templates: Vec<String>,
}

/// Whether the role gate of `state` admits `principal` to `class`.
fn role_admits(state: &AppState, principal: &Principal, class: OperationClass) -> bool {
    state
        .authz()
        .as_deref()
        .and_then(AuthzHandle::rbac)
        .is_none_or(|rbac| rbac.admits(class, &principal.roles))
}

/// Whether the role and the scopes of `principal` reach `requirement` of `class`.
fn reaches(
    state: &AppState,
    principal: Option<&Principal>,
    class: OperationClass,
    requirement: &Requirement,
) -> bool {
    // NOTE: our own design, a server with authentication off is open, as its admin review is.
    principal.is_none_or(|principal| {
        let person = class == OperationClass::Clinical
            && !writes_a_definition(requirement)
            && (acts_for_the_person(principal) || bound_person_alone(principal));
        (person || role_admits(state, principal, class)) && check(requirement, principal).is_ok()
    })
}

/// Whether the caller's role and scopes read clinical data at all; each record is judged
/// beside it.
pub(crate) fn reads_records(state: &AppState) -> bool {
    let principal = current_principal();
    let read = ehr_data(Permission::Read);
    reaches(state, principal.as_deref(), OperationClass::Clinical, &read)
}

async fn run(state: &AppState, parts: &RequestParts) -> Result<Response, RestError> {
    let principal = current_principal();
    let admits = |class: OperationClass, requirement: &Requirement| {
        reaches(state, principal.as_deref(), class, requirement)
    };
    let product = product_requirement(ferroehr::config::auth::product_scope(
        &state.config().auth.shared,
    ));
    let store = Requirement::OpenEhr {
        family: ResourceFamily::Template,
        permission: Permission::Create,
        resource: None,
    };
    let reach = Reach {
        records: reads_records(state),
        administrator: admits(OperationClass::Admin, &product),
        // A representative reads the log of each record they name and represent.
        access_log: access_log_query::standing(state) != LogStanding::Refused
            || principal.as_deref().is_some_and(represents_nobody_named),
        parties: admits(OperationClass::Clinical, &product),
        definitions: admits(OperationClass::Clinical, &store),
        barred_templates: state.backend().barred_templates().await?,
    };
    Ok(negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &reach,
    ))
}
