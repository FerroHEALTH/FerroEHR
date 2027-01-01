// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The policy-enforcement point (PEP) for the ITS-REST surface: the SMART
//! resource-scope and launch-context gate of a COMPOSITION operation, driven
//! from the generic dispatch mount (`crate::api`).
//!
//! SMART takes its scope grammar and launch-context binding from
//! `ITS-REST/docs/smart_app_launch/master08-scopes.adoc` §Resource Scopes and
//! `master07-*.adoc` §Context Selection, and the 401/403 discipline from
//! `.../overview/Requests_and_responses.md` §Authentication and authorization.
//!
//! The gate runs after the access evaluator and RBAC: pre-checks before the
//! backend call, post-checks on a successful response. A deny is a `403` and a
//! lookup failure a `503` or `500`, each carrying the [`Principal`] for the
//! ATNA layer.

use axum::response::{IntoResponse, Response};

use crate::api::operation::{CompositionGate, Operation, Verb, operation};
use openehr_its::rest::runtime::ApiError;

use ferroehr::error::ServiceError;
use ferroehr::service::ehr::scope::{Doing, ScopeJudge};
use ferroehr::system_log::categories::{AccessedContent, ContentIds};

use crate::api::RequestParts;
use crate::extensions::access::authn::{Principal, current_principal};
use crate::overview::error::RestError;
use crate::overview::version_id::{if_match_field, require_if_match};

use crate::extensions::access::authn::gates::{ScopeRefused, reaches_parties};
use crate::smart::routes;
use crate::state::AppState;
use ferroehr::aql::sql::composition_reads::CompositionReads;
use ferroehr::versioning::object_version_id::{UidAddress, parse_uid_based_id};
use ferrohealth_smart::guard::Requirement;
use ferrohealth_smart::openehr;
use ferrohealth_smart::openehr::smart_scopes::{
    Permission, ResourceFamily, ResourceSelector, SmartScope,
};

/// Post-check a successful response: the SMART gate of a COMPOSITION read.
pub(crate) async fn post_check(state: &AppState, op: &'static str, resp: Response) -> Response {
    if !resp.status().is_success() {
        return resp;
    }
    let object = resp
        .extensions()
        .get::<crate::system_log::middleware::AuditObject>()
        .cloned();
    match smart_post(state, op, object).await {
        Ok(()) => resp,
        Err(deny) => deny,
    }
}

/// Extracts the composition template id from the request body, or from the
/// `openehr-template-id` request header for a FLAT/STRUCTURED body
/// (`Requests_and_responses` §openehr-template-id).
async fn composition_template(state: &AppState, parts: &RequestParts) -> Option<String> {
    let h = &parts.headers;
    if crate::formats::dispatch::is_simplified_body(h) {
        // A header that names no one template is refused where the body is read.
        return crate::formats::dispatch::header_template_id(h).ok()?;
    }
    // The same decode the commit seam performs, a draft's included, kept for it
    // so the body is decoded once.
    let profile = state.config().spec_profile;
    let composition = crate::api::ehr::composition::canonical(h, &parts.body, profile)
        .await
        .ok()?;
    let template = composition.template_id().map(str::to_owned);
    parts.composition.keep(composition);
    template
}

/// A 403 carrying the principal (audited by the ATNA layer).
fn forbidden(principal: &Principal, detail: &str) -> Response {
    let mut resp =
        RestError::from(ApiError::Forbidden(format!("access denied: {detail}"))).into_response();
    resp.extensions_mut()
        .insert(std::sync::Arc::new(principal.clone()));
    resp
}

/// A fail-closed refusal carrying the principal: `503` plus `Retry-After` when
/// the failure is a call status of `service_overloaded` (no database
/// connection could be obtained, so the request can be repeated), else `500`.
fn lookup_error(
    principal: &Principal,
    step: &'static str,
    error: &(dyn std::error::Error + 'static),
) -> Response {
    let overloaded = std::iter::successors(Some(error), |e| e.source())
        .filter_map(<dyn std::error::Error>::downcast_ref::<ServiceError>)
        .find_map(|err| match err {
            ServiceError::Overloaded(curated) => Some(&*curated.message),
            _ => None,
        });
    let mut resp = match overloaded {
        Some(message) => {
            RestError::from(ApiError::ServiceUnavailable(message.to_owned())).into_response()
        }
        None => RestError::from(crate::overview::error::internal_fault_caused(step, error))
            .into_response(),
    };
    resp.extensions_mut()
        .insert(std::sync::Arc::new(principal.clone()));
    resp
}

/// The SMART gate of a COMPOSITION write, on the template its body names
/// (master08 §Resource Scopes, `composition-<templateId>`), checked before
/// the backend call: `Err(response)` short-circuits the dispatch with a ready
/// 403/500. An update is held to the template of the version it follows too
/// ([`followed_template_covered`]). A delete's uid is checked here, and its template, the template of
/// the version it deletes, on its gate read ([`CredentialScope`], #6271).
/// Inert without an authenticated principal, which only an unauthenticated
/// surface lacks.
pub(crate) async fn pre_check(
    state: &AppState,
    op: &'static str,
    parts: &RequestParts,
) -> Result<(), Response> {
    let Some(row) = operation(op).filter(|row| row.composition == CompositionGate::Write) else {
        return Ok(());
    };
    let Some(principal) = current_principal() else {
        return Ok(());
    };
    if row.verb == Verb::Delete {
        return match parts.path.get("uid_based_id") {
            Some(uid) => addressed(&principal, uid).map(drop),
            None => smart_composition(&principal, op, None),
        };
    }
    let template = composition_template(state, parts).await;
    smart_composition(&principal, op, template.as_deref())?;
    if row.verb == Verb::Update {
        followed_template_covered(state, &principal, op, (parts, template.as_deref())).await?;
    }
    Ok(())
}

/// The SMART gate of an update on the template of the version its `If-Match`
/// names: the update may name another template (`named`), and its scope covers
/// both the composition it replaces and the one it writes.
///
/// The update commits only on the version `If-Match` names, and a stored
/// version keeps its template, so nothing moves between this read and the
/// commit. A scope over every template reads nothing, and only such a scope
/// covers a version of no known template, as on a read and a delete. A
/// version the store does not hold is left to the update's own `404` and `412`.
async fn followed_template_covered(
    state: &AppState,
    principal: &Principal,
    op: &'static str,
    (parts, named): (&RequestParts, Option<&str>),
) -> Result<(), Response> {
    if smart_composition(principal, op, None).is_ok() {
        return Ok(());
    }
    // The update answers a missing or malformed `If-Match` with its own 400.
    let Ok(Some(followed)) = if_match_field(&parts.headers) else {
        return Ok(());
    };
    let Ok(followed) = require_if_match(followed) else {
        return Ok(());
    };
    addressed(principal, followed.value())?;
    let stored = state
        .backend()
        .stored_template(&followed)
        .await
        .map_err(|e| lookup_error(principal, "resolve the composition template", &e))?;
    match stored {
        Some(stored) if stored.as_deref() != named => {
            smart_composition(principal, op, stored.as_deref())
        }
        _ => Ok(()),
    }
}

/// What the credential of the running request's principal covers, asked by a
/// request whose body and stored version tell what it does ([`ScopeJudge`]);
/// everything is covered without a principal, as [`pre_check`] is inert.
pub(crate) struct CredentialScope<'a> {
    principal: Option<std::sync::Arc<Principal>>,
    state: &'a AppState,
}

impl<'a> CredentialScope<'a> {
    /// The credential of the running request's principal, on the server `state`.
    pub(crate) fn current(state: &'a AppState) -> Self {
        Self {
            principal: current_principal(),
            state,
        }
    }

    /// What the service answered a request it judged on this credential: its
    /// value, or the [`Self::refusal`] of what the credential does not cover.
    ///
    /// # Errors
    /// Every other refusal of the service.
    pub(crate) fn judged<T>(
        &self,
        answered: Result<T, ServiceError>,
    ) -> Result<Result<T, Response>, RestError> {
        match answered {
            Ok(value) => Ok(Ok(value)),
            Err(ServiceError::ScopeRefused(refused)) => Ok(Err(self.refusal(&refused.message))),
            Err(other) => Err(RestError::from(other)),
        }
    }

    /// The `403` of what the credential does not cover, saying `told`, as
    /// [`pre_check`] answers it.
    pub(crate) fn refusal(&self, told: &str) -> Response {
        match &self.principal {
            Some(principal) => scope_refusal(principal, told),
            None => RestError::from(ApiError::Forbidden(format!("access denied: {told}")))
                .into_response(),
        }
    }

    /// The refusal [`pre_check`] answered a delete before its gate read
    /// judged the scope, for a delete refused before it reaches that read:
    /// the scope judged on the template the store holds for its uid, so a
    /// malformed request answers as before (#6271).
    pub(crate) async fn refused_unread(&self, parts: &RequestParts) -> Option<Response> {
        let principal = self.principal.as_ref()?;
        let uid = parts.path.get("uid_based_id").map(String::as_str);
        match composition_template_of(self.state, principal, uid).await {
            Ok(template) => {
                smart_composition(principal, alone(Doing::Deleting), template.as_deref()).err()
            }
            Err(deny) => Some(deny),
        }
    }
}

impl std::fmt::Debug for CredentialScope<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialScope").finish_non_exhaustive()
    }
}

impl ScopeJudge for CredentialScope<'_> {
    fn covers(&self, doing: Doing, template: Option<&str>) -> bool {
        self.principal
            .as_ref()
            .is_none_or(|principal| smart_composition(principal, alone(doing), template).is_ok())
    }

    fn covers_parties(&self) -> bool {
        let auth = &self.state.config().auth.shared;
        let product = routes::product_requirement(ferroehr::config::auth::product_scope(auth));
        self.principal
            .as_ref()
            .is_none_or(|principal| reaches_parties(&product, principal))
    }

    fn own_party(&self) -> Option<uuid::Uuid> {
        let own = self.principal.as_ref()?.own.as_ref()?;
        // NOTE: our own design, the binding names a PERSON of this store by its container, and
        // an id that is no UUID names none, so the caller has no own party here.
        own.id().parse().ok()
    }

    fn covers_archetype_update(&self) -> bool {
        // NOTE: our own design, master08 §Resource Scopes names no archetype family: an archetype
        // is held to the `template-` family over every template, as its upload is.
        let update = Requirement::OpenEhr {
            family: ResourceFamily::Template,
            permission: Permission::Update,
            resource: None,
        };
        self.principal
            .as_ref()
            .is_none_or(|principal| routes::check(&update, principal).is_ok())
    }
}

/// The operation that does `doing` to one COMPOSITION, whose row of the operation
/// table names the permission it needs.
///
/// The `EHR_STATUS`, the directory and the settings of an EHR are held to the same
/// `composition-` family, so a member of a CONTRIBUTION that is one of them is too.
const fn alone(doing: Doing) -> &'static str {
    match doing {
        Doing::Creating => "composition_create",
        Doing::Updating => "composition_update",
        Doing::Deleting => "composition_delete",
    }
}

/// Whether the scopes of the running request's principal cover the read `op` of a COMPOSITION of
/// `template`; every caller's do without a principal, as [`pre_check`] is inert.
pub(crate) fn reads_composition(op: &str, template: Option<&str>) -> bool {
    current_principal().is_none_or(|principal| smart_composition(&principal, op, template).is_ok())
}

/// The SMART gate of a COMPOSITION read, on the template of the version the
/// dispatch returned (`object`, the ids it recorded): the template its content
/// ids name, read again only when the response names none (#5773).
async fn smart_post(
    state: &AppState,
    op: &'static str,
    object: Option<crate::system_log::middleware::AuditObject>,
) -> Result<(), Response> {
    if operation(op).is_none_or(|row| row.composition == CompositionGate::None) {
        return Ok(());
    }
    let Some(principal) = current_principal() else {
        return Ok(());
    };
    let template = if let Some(ids) = served_ids(object.as_ref()) {
        ids.template_id.clone()
    } else {
        let uid = object.as_ref().and_then(|o| o.uid.as_deref());
        composition_template_of(state, &principal, uid).await?
    };
    smart_composition(&principal, op, template.as_deref())
}

/// The content ids of the one version `object` names, `None` when the
/// response names no single one.
fn served_ids(object: Option<&crate::system_log::middleware::AuditObject>) -> Option<&ContentIds> {
    let Some(AccessedContent::Objects(ids)) = object?.content.as_ref() else {
        return None;
    };
    ids.first().filter(|_| ids.len() == 1)
}

/// Checks the `composition-` requirement of `op` on `template` for
/// `principal`; which EHR it reaches is the access evaluator's decision.
///
/// An unresolved template is covered only by a grant on every template, `*`
/// or `**` (master08 §Resource Scopes).
fn smart_composition(
    principal: &Principal,
    op: &str,
    template: Option<&str>,
) -> Result<(), Response> {
    let requirement = Requirement::OpenEhr {
        family: ResourceFamily::Composition,
        permission: operation(op).map_or(Permission::Read, Operation::permission),
        resource: template.map(str::to_owned),
    };
    routes::check(&requirement, principal).map_err(|reason| {
        tracing::debug!(reason, "a SMART on openEHR requirement was not met");
        scope_refusal(principal, "the credential does not permit this request")
    })
}

/// The templates whose COMPOSITIONs the running request's principal reads
/// through a query: the patterns of its `composition-` read grants that count
/// for it, or every template without a principal or under a grant on every
/// template (master08 §Resource Scopes, #7406).
pub(crate) fn composition_reads() -> CompositionReads {
    current_principal().map_or(CompositionReads::Every, |principal| reads_of(&principal))
}

/// The [`composition_reads`] of `principal`.
fn reads_of(principal: &Principal) -> CompositionReads {
    let every = Requirement::OpenEhr {
        family: ResourceFamily::Composition,
        permission: Permission::Read,
        resource: None,
    };
    if routes::check(&every, principal).is_ok() {
        return CompositionReads::Every;
    }
    let scopes = principal
        .access
        .caller()
        .map_or_default(ferrohealth_smart::resource::Caller::openehr_scopes);
    // NOTE: master08 §Resource Scopes, a pattern matches its own text, so a read grant
    // counts for the caller when it covers the template its pattern names.
    let counted = scopes.iter().filter_map(|scope| {
        let SmartScope::Resource(resource) = scope else {
            return None;
        };
        let ResourceSelector::Composition(pattern) = &resource.resource else {
            return None;
        };
        openehr::granted(
            std::slice::from_ref(scope),
            ResourceFamily::Composition,
            Permission::Read,
            Some(pattern.as_str()),
            principal.honoured,
        )
        .then_some(pattern.as_str())
    });
    CompositionReads::of_patterns(counted)
}

/// The `403` of a requirement `principal` does not meet, saying `told`.
fn scope_refusal(principal: &Principal, told: &str) -> Response {
    let mut resp = forbidden(principal, told);
    resp.extensions_mut().insert(ScopeRefused);
    resp
}

/// The object `uid` names, and its version when it names one.
fn addressed(principal: &Principal, uid: &str) -> Result<UidAddress, Response> {
    parse_uid_based_id(uid)
        .map_err(|e| forbidden(principal, &format!("unaddressable resource id: {e}")))
}

/// Returns the template of the COMPOSITION version `uid` names, read from the
/// store, or `None` when the request names no version.
async fn composition_template_of(
    state: &AppState,
    principal: &Principal,
    uid: Option<&str>,
) -> Result<Option<String>, Response> {
    let Some(uid) = uid else {
        return Ok(None);
    };
    let named = addressed(principal, uid)?;
    let backend = state.backend();
    let stored = match &named.version {
        Some(version) => backend.stored_template(version).await.map(Option::flatten),
        None => backend.template_of_version(named.vo_id, None).await,
    };
    stored.map_err(|e| lookup_error(principal, "resolve the composition template", &e))
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "a test builds the Principal's claim map directly; the claim set \
                  is RFC 7519-open, so the fixtures name serde_json's types"
    )]

    use std::sync::Arc;

    use http::StatusCode;

    use ferrohealth_smart::resource::{Access, Caller, Honoured};

    use super::*;

    // ── SMART scope + launch-context gate on COMPOSITION operations ────────
    //    (master08 §Resource Scopes; master07 §Context Selection)

    fn principal_with_scopes(scope: &str, claims: &serde_json::Value) -> Principal {
        principal_honoured(scope, claims, Honoured::default())
    }

    fn principal_honoured(
        scope: &str,
        claims: &serde_json::Value,
        honoured: Honoured,
    ) -> Principal {
        let caller = crate::test_support::person("alice", scope)
            .with_issuer("https://as.example".to_owned())
            .with_claims(claims.as_object().cloned().unwrap_or_default());
        Principal::new(
            Access::Caller(Arc::new(caller)),
            vec!["USER".to_owned()],
            honoured,
        )
    }

    #[test]
    fn smart_user_scope_permits_its_template() {
        let p = principal_with_scopes("user/composition-Vitals.v1.r", &serde_json::json!({}));
        assert!(smart_composition(&p, "composition_get", Some("Vitals.v1")).is_ok());
        let other = smart_composition(&p, "composition_get", Some("Labs.v1"))
            .expect_err("another template is not granted");
        assert_eq!(other.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn smart_permission_mismatch_denies() {
        // A read-only scope cannot authorise a create.
        let p = principal_with_scopes("user/composition-*.r", &serde_json::json!({}));
        assert!(smart_composition(&p, "composition_create", Some("Vitals.v1")).is_err());
    }

    /// SMART on openEHR scopes are enforced on every route: a token carrying no
    /// resource scope is refused on a COMPOSITION operation (master08 §Scopes:
    /// the platform validates requested scopes against its access policy).
    #[test]
    fn smart_a_token_without_a_resource_scope_is_refused() {
        let p = principal_with_scopes("openid profile", &serde_json::json!({}));
        assert!(smart_composition(&p, "composition_create", Some("Vitals.v1")).is_err());
    }

    /// A Basic user holds the scopes `[[auth.basic.users]]` grants it, and
    /// none beyond them.
    #[test]
    fn smart_a_basic_caller_holds_its_configured_scopes() {
        let granted = Principal::new(
            Access::Caller(Arc::new(Caller::basic(
                "alice".to_owned(),
                "user/composition-*.cruds",
            ))),
            vec!["USER".to_owned()],
            Honoured::default(),
        );
        assert!(smart_composition(&granted, "composition_create", Some("Vitals.v1")).is_ok());
        let bare = Principal::new(
            Access::Caller(Arc::new(Caller::basic("bob".to_owned(), ""))),
            vec!["USER".to_owned()],
            Honoured::default(),
        );
        assert!(smart_composition(&bare, "composition_create", Some("Vitals.v1")).is_err());
    }

    /// An unresolved template is covered only by a grant on every template.
    #[test]
    fn smart_an_unresolved_template_needs_a_wildcard() {
        let specific =
            principal_with_scopes("user/composition-Vitals.v1.r", &serde_json::json!({}));
        assert!(smart_composition(&specific, "composition_get", None).is_err());
        let every = principal_with_scopes("user/composition-*.r", &serde_json::json!({}));
        assert!(smart_composition(&every, "composition_get", None).is_ok());
    }

    /// A `patient/` grant from a bound issuer meets the `composition-`
    /// requirement by its family and permission alone, naming no EHR: the
    /// access evaluator holds the caller to the EHR of its
    /// launch context (`master07 §Context Selection`, #5606), which
    /// `access_evaluator_patient_http` pins end to end.
    #[test]
    fn smart_patient_scope_is_checked_for_its_family_and_permission() {
        let bound = Honoured {
            backend: false,
            patient: true,
        };
        for claims in [
            serde_json::json!({ "ehrId": "ehr-1" }),
            serde_json::json!({}),
            serde_json::json!({ "patient": "ehr-1" }),
        ] {
            let p = principal_honoured("patient/composition-*.r", &claims, bound);
            assert!(
                smart_composition(&p, "composition_get", Some("Vitals.v1")).is_ok(),
                "{claims}: the read grant meets a read"
            );
            let create = smart_composition(&p, "composition_create", Some("Vitals.v1"))
                .expect_err("a read grant does not meet a create");
            assert_eq!(create.status(), StatusCode::FORBIDDEN);
        }
    }

    /// A `patient/` grant from an issuer FerroEHR has not bound grants nothing.
    #[test]
    fn smart_patient_scope_of_an_unbound_issuer_grants_nothing() {
        let p = principal_with_scopes(
            "patient/composition-*.r",
            &serde_json::json!({ "ehrId": "ehr-1" }),
        );
        assert!(smart_composition(&p, "composition_get", Some("Vitals.v1")).is_err());
    }

    #[test]
    fn smart_user_scope_needs_no_patient_binding() {
        let p = principal_with_scopes("user/composition-*.r", &serde_json::json!({}));
        assert!(smart_composition(&p, "composition_get", Some("Vitals.v1")).is_ok());
    }

    /// Only the COMPOSITION operations are gated here; the tags are held to
    /// every template by the middleware.
    #[test]
    fn smart_composition_ops_are_the_composition_family() {
        let smart_composition_op =
            |op| operation(op).is_some_and(|row| row.composition != CompositionGate::None);
        assert!(smart_composition_op("composition_get"));
        assert!(smart_composition_op(
            "versioned_composition_revision_history"
        ));
        assert!(!smart_composition_op("composition_tags_get"));
        assert!(!smart_composition_op("ehr_create"));
    }
}
