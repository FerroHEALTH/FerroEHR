// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Router assembly: FerroEHR's routes inside the family stack.
//!
//! Every ITS-REST resource path is relative to the configured API base path
//! (overview `Resources.md` §Resource identification), so the generated API
//! surface ([`crate::api`]) nests under `api.base_path`. The `/rest/status`
//! document hangs off the `/ferroehr/rest` root and the System Options manifest
//! answers at the base-path root itself.
//!
//! [`routes`] is FerroEHR's own: over the nested API, innermost first, the
//! caller rate (`[server.caller_rate]`, keyed on the authenticated subject),
//! authentication, the ATNA audit (wrapping auth so it observes auth
//! rejections) and the clinical body tier; then CORS over the whole surface,
//! with the System Options `OPTIONS` endpoint mounted beside it, since the CORS
//! layer would otherwise treat it as a preflight. [`router`] wraps those routes
//! in `ferrohealth_server::stack::app`, which adds, from the outside in, the
//! API security headers (`ferrohealth_server::api_headers`), the overload
//! bound, the request id, the request log, the client address, the refusal
//! and panic rendering, the panic catch, the request timeout, the body limit,
//! the request decoding and compression, beside the health routes, and writes
//! its panics and refusals as RFC 9457 problem details ([`stack_policy`]). A
//! request the bound refuses leaves no request line, and every FerroEHR layer
//! runs inside the bound. The trailing-slash normalization runs before
//! routing.
//!
//! The overload bound covers every FerroEHR route and never the health routes,
//! so an orchestrator can always probe an overloaded server. No openEHR spec
//! governs server overload — our own design (RFC 9110 §15.6.4).

#![allow(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction); the carriers here are \
              cfg(test)-only, so #[expect] would be unfulfilled in the non-test build"
)]

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::middleware::from_fn_with_state;
use axum::response::Response;
use ferroehr::telemetry::stage::{self, Stage};
use ferrohealth_server::caller_rate::{self, CallerKey, CallerLimit};
use ferrohealth_server::health::Health;
use ferrohealth_server::panic::PanicBody;
use ferrohealth_server::refusal::RefusalBody;
use ferrohealth_server::request_id::RequestIds;
use ferrohealth_server::section::ServerSection;
use ferrohealth_server::stack::{self, StackPolicy};
use http::StatusCode;
use http::header::AUTHORIZATION;
use tower::{Layer as _, ServiceBuilder};
use tower_http::cors::CorsLayer;
use tower_http::normalize_path::NormalizePathLayer;
use tower_http::sensitive_headers::SetSensitiveRequestHeadersLayer;

use crate::api::system;
use crate::extensions::access::authn::{self, Authenticator, Principal};
use crate::extensions::management::{self, ManagementState, Observability};
use crate::extensions::openapi;
use crate::overview::problem::{self, FhirBase};
use crate::overview::{error, status};
use crate::smart;
use crate::state::AppState;
use ferroehr::config::management::AccessLevel;

/// Assembles the full application: [`routes`] inside the family stack, the
/// management surface merged when it shares the main listener, and the
/// trailing-slash normalization.
pub fn router(state: AppState, authenticator: Arc<Authenticator>) -> Router {
    let cfg = state.config().clone();
    let observability = state.observability().clone();
    let product = routes(state.clone(), &authenticator);
    // Only when enabled and not bound to a separate port (which the binary
    // serves on its own listener).
    let product = if observability.management.enabled && observability.management.listen.is_none() {
        product.merge(audited_management(state, authenticator))
    } else {
        product
    };
    let health = Health::new(
        observability.health.clone(),
        observability.lifecycle.clone(),
    );
    let app = stack::app(
        product,
        health,
        &cfg.server,
        stack_policy(&observability, FhirBase::of(&cfg.api.rest_root())),
    );
    normalized(app)
}

/// Runs the request inside [`ferroehr::db::acquire::request_scope`], so it
/// keeps the connection a pool lent it between its statements and queues
/// for that pool once for each stretch of statements on it.
///
/// No openEHR spec governs connection handling: our own design.
pub(crate) async fn one_connection_per_request(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    ferroehr::db::acquire::request_scope(next.run(request)).await
}

/// The one layer around the authentication of every API request (#6329):
/// the body bounded by its route family's limit before it is read, buffered
/// or audited ([`crate::limits`]), the ATNA audit ([`crate::system_log`]),
/// and the bound `PERSON`s' names dropped when the request's commit changed
/// the binding side table, which a first login may do, the answer held until
/// the access fences of that change hold ([`crate::binding_changes`]).
async fn request_layer(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let writes = !request.method().is_safe();
    let audited = async {
        let request = match crate::limits::bounded(&state, request).await {
            Ok(request) => request,
            Err(refusal) => return *refusal,
        };
        let audit = crate::system_log::middleware::middleware(State(state.clone()), request, next);
        stage::instrument(Stage::Entry, audit).await
    };
    let ((response, changed), fenced) =
        ferroehr::party_binding::fence::tracking(ferroehr::party_binding::request::scope(
            writes,
            ferroehr::party_binding::live::tracking(audited),
        ))
        .await;
    if changed {
        state.backend().bindings().forget_names();
    }
    crate::binding_changes::fenced(state.backend(), fenced, response).await
}

/// The API routes under the layers that run after the caller is decided:
/// the connections returned once the handler answered and, with `limit`, the
/// per-caller limit, which a first run and its rerun share. Added before the
/// authentication layer, which in axum's outermost-last ordering puts them
/// inside: the subject the limit keys on exists only after authentication.
fn routed(namespaces: &crate::api::Namespaces, limit: Option<CallerLimit>) -> Router<AppState> {
    let api = crate::api::api_router(namespaces)
        .method_not_allowed_fallback(error::method_not_allowed_handler)
        .layer(axum::middleware::from_fn(release_after_handler));
    match limit {
        Some(limit) => api
            .layer(from_fn_with_state(limit, caller_rate::limit))
            .layer(axum::middleware::from_fn(caller_key)),
        None => api,
    }
}

/// Returns the request's connections to their pools once the handler has
/// answered ([`ferroehr::db::acquire::release_held`]), so the layers after it
/// (the authorization post-check, the audit record) hold none (#5774).
///
/// No openEHR spec governs connection handling: our own design.
pub(crate) async fn release_after_handler(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let response = stage::instrument(Stage::Handler, next.run(request)).await;
    ferroehr::db::acquire::release_held();
    response
}

/// The management surface inside the audit trail (#3244): every management
/// request is recorded as a system-domain access, `/management/loggers` writes
/// included.
fn audited_management(state: AppState, authenticator: Arc<Authenticator>) -> Router {
    management::router(ManagementState::from_app_state(
        &state,
        authenticator,
        management_rbac(&state),
    ))
    .layer(from_fn_with_state(
        state,
        crate::system_log::middleware::middleware,
    ))
}

/// FerroEHR's routes without the family stack.
///
/// The ITS-REST API behind authentication, nested under the base path, the
/// status and SMART-discovery endpoints, the optional Swagger UI and the System
/// Options manifest.
pub fn routes(state: AppState, authenticator: &Arc<Authenticator>) -> Router {
    let cfg = state.config().clone();
    let rest_root = cfg.api.rest_root();
    let namespaces = crate::api::Namespaces::of(&cfg.api);

    // A known path called with a method it does not serve renders `405` as
    // problem details (overview §HTTP Methods); axum supplies the mandatory `Allow`
    // (RFC 9110 §15.5.6) from the matched route's method set. An unrecognized
    // method is `405` too: a catch-all fallback would report every unknown path
    // `501` instead of `404`.
    // NOTE: the overview's SHOULD-`501` (`Requests_and_responses.md` §HTTP
    // Methods) is honoured for a recognised but unimplemented operation via
    // `ApiError::NotImplemented`.
    let limit = cfg.server.caller_rate.map(CallerLimit::new);
    let api = routed(&namespaces, limit.clone());
    // NOTE: our own design (#7680), a ride's rerun is routed through the same routes again, below
    // the limits and the audit, so routing builds its own extensions and nothing records twice.
    let rerun = routed(&namespaces, limit)
        .layer(axum::middleware::from_fn(authn::run::rerun))
        .with_state(state.clone());
    let api = api.layer(from_fn_with_state(
        authn::AuthLayer {
            authenticator: Arc::clone(authenticator),
            authz: state.authz(),
            patient_data: authn::assurance::PatientDataGate::new(
                authenticator.bearer_admitted(),
                &cfg.assurance,
                &cfg.strong_clients,
                namespaces.clone(),
                ferroehr::config::auth::realm(&cfg.auth.shared),
            )
            .map(Arc::new),
            smart: Arc::new(smart::routes::SmartRoutes::new(
                &namespaces,
                ferroehr::config::auth::product_scope(&cfg.auth.shared),
            )),
            served: Arc::new(crate::api::served::ServedMethods::new(&namespaces)),
            rides: Arc::new(authn::run::Rides::new(&namespaces)),
            service: state.backend_handle(),
            rerun,
        },
        |layer: State<authn::AuthLayer>,
         req: axum::extract::Request,
         next: axum::middleware::Next| {
            stage::instrument(
                Stage::Authentication,
                authn::run::middleware(layer, req, next),
            )
        },
    ));
    let api = api.layer(from_fn_with_state(state.clone(), request_layer));
    // Outermost, so every statement of the request, its authorization
    // lookups included, runs on the one connection each pool lent it.
    let api = api.layer(axum::middleware::from_fn(one_connection_per_request));

    // A path no route serves answers a `404` problem, never an empty body.
    let inner = mount_public_surface(&cfg, &state, authenticator, api, &rest_root)
        .fallback(|| async {
            error::status_error_response(
                StatusCode::NOT_FOUND,
                "no resource is served at this path",
            )
        })
        .layer(from_fn_with_state(
            FhirBase::of(&rest_root),
            problem::finish,
        ));

    let cors = cors_layer(cfg.api.cors.as_ref());
    let inner: Router = inner
        .layer(
            ServiceBuilder::new()
                .layer(SetSensitiveRequestHeadersLayer::new(std::iter::once(
                    AUTHORIZATION,
                )))
                .layer(cors),
        )
        .with_state(state);

    // The manifest advertises the live mounted-group set, so it never names a
    // group that answers 404; extension families declare themselves through the
    // served OpenAPI document instead.
    // NOTE: no released text says what `endpoints` must contain — the System API
    // chapter is a stub and `schemas/others/Options.yaml` gives only
    // `array of string` — so the content above is our own adjudication.
    let mut endpoints = vec![
        "/ehr".to_owned(),
        "/definition".to_owned(),
        "/query".to_owned(),
        "/demographic".to_owned(),
    ];
    if cfg.api.admin {
        endpoints.push("/admin".to_owned());
    }
    let manifest = Arc::new(system::options::SystemManifest::new(
        cfg.api.options.clone(),
        endpoints,
    ));

    // The API base-path root is the one location the System API defines
    // (`system.openapi.yaml`: servers `{baseUrl}/v1`, path `/`). The route is
    // merged beside the CORS-wrapped surface so `OPTIONS` is not eaten as a
    // preflight.
    inner.merge(Router::new().route(&cfg.api.base_path, system::options::route(manifest)))
}

/// The CORS layer `[api.cors]` describes (Fetch Standard §3.2.3); absent, a
/// layer that sends no CORS header.
fn cors_layer(config: Option<&ferroehr::config::rest::CorsConfig>) -> CorsLayer {
    use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, ExposeHeaders};
    let Some(config) = config else {
        return CorsLayer::new();
    };
    // NOTE: `CorsConfig::errors` refuses at boot every value these parses would drop.
    let origins = config
        .allow_origins
        .iter()
        .filter_map(|origin| http::HeaderValue::try_from(origin.as_str()).ok());
    let names = |values: &[String]| -> Vec<http::HeaderName> {
        values
            .iter()
            .filter_map(|value| http::HeaderName::try_from(value.as_str()).ok())
            .collect()
    };
    let methods: Vec<http::Method> = config
        .allow_methods
        .iter()
        .filter_map(|method| http::Method::try_from(method.as_str()).ok())
        .collect();
    let mut layer = CorsLayer::new()
        .allow_origin(if config.any_origin() {
            AllowOrigin::any()
        } else {
            AllowOrigin::list(origins)
        })
        .allow_methods(if methods.is_empty() {
            AllowMethods::mirror_request()
        } else {
            AllowMethods::list(methods)
        })
        .allow_headers(if config.allow_headers.is_empty() {
            AllowHeaders::mirror_request()
        } else {
            AllowHeaders::list(names(&config.allow_headers))
        })
        .expose_headers(ExposeHeaders::list(names(&config.expose_headers)))
        .allow_credentials(config.allow_credentials);
    if let Some(max_age) = config.max_age {
        layer = layer.max_age(max_age.get());
    }
    layer
}

/// Puts the authenticated subject on the request as the caller the
/// `[server.caller_rate]` limit keys on.
///
/// Runs inside the authentication layer, so [`Principal`] is in the request
/// extensions. A request without one means authentication is disabled
/// altogether; those share a single key, which is the honest behaviour: with no
/// identity there is nothing fairer to key on. No openEHR spec governs request
/// rates — our own design.
pub(crate) async fn caller_key(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let subject = request.extensions().get::<Arc<Principal>>().map_or_else(
        || Arc::from("-"),
        |principal| Arc::from(principal.subject.as_str()),
    );
    request.extensions_mut().insert(CallerKey(subject));
    next.run(request).await
}

/// What FerroEHR decides inside the family stack.
///
/// A panic and each refusal the stack writes (`408`, `413`, `429`, `503`)
/// answer as problem details, or as an `OperationOutcome` under the FHIR base
/// ([`problem::stack_answer`]). The request log is the one the observability
/// bundle carries, and the admission records its waits and refusals on the
/// meter of its telemetry, beside the request log's metrics.
#[must_use]
pub fn stack_policy(observability: &Observability, fhir: FhirBase) -> StackPolicy {
    StackPolicy {
        panic_body: panic_body(fhir.clone()),
        refusal_body: refusal_body(fhir),
        request_log: observability.request_log.clone(),
        meter: observability
            .telemetry
            .as_ref()
            .map(|telemetry| telemetry.meter(ferroehr::telemetry::metrics::SCOPE)),
    }
}

/// Renders a panicked handler as a `500` problem with the curated opaque
/// detail; the panic payload never reaches the body or the log.
fn panic_body(fhir: FhirBase) -> PanicBody {
    Arc::new(move |uri, ids: RequestIds<'_>| {
        problem::stack_answer(
            &fhir,
            uri,
            ids.server,
            StatusCode::INTERNAL_SERVER_ERROR,
            error::INTERNAL_MESSAGE,
        )
    })
}

/// Renders a refusal the stack writes itself as a problem, keeping its
/// status.
///
/// A handler that outruns the request timeout is a `503` (RFC 9110 §15.6.4)
/// and a body still arriving then a `408` (RFC 9110 §15.5.9). `408` is a
/// predefined status (`Requests_and_responses.md` §HTTP status codes) and
/// `413`, `429` and `503` additional codes the same section permits. The
/// `instance` names the server's request id, as [`panic_body`]'s does.
fn refusal_body(fhir: FhirBase) -> RefusalBody {
    Arc::new(move |uri, ids: RequestIds<'_>, status, reason| {
        problem::stack_answer(&fhir, uri, ids.server, status, reason)
    })
}

/// Trims a trailing slash before routing, so `/ehr/` and `/ehr` reach one route.
fn normalized(app: Router) -> Router {
    Router::new().fallback_service(NormalizePathLayer::trim_trailing_slash().layer(app))
}

/// Mounts the public, pre-auth surface around the API tree: the REST-root
/// status surface, the config-gated SMART `/.well-known/smart-configuration`
/// document (SMART master04 §Service Discovery; an empty router when SMART is
/// disabled), and the Swagger UI plus `OpenAPI` documents at the access level
/// `api.openapi_ui` names — `public` is open, `private`/`admin_only` sit
/// behind the same access guard the management endpoints use, `off` is not
/// mounted.
///
/// No openEHR spec governs this — our own operational surface. The health
/// routes are the family stack's, outside these routes and their guards.
fn mount_public_surface(
    cfg: &crate::config::AppConfig,
    state: &AppState,
    authenticator: &Arc<Authenticator>,
    api: Router<AppState>,
    rest_root: &str,
) -> Router<AppState> {
    // A pure function of static configuration, built once inside the router.
    let discovery = smart::discovery::router(cfg, rest_root, authenticator);

    let mut inner = Router::new()
        .merge(api)
        .merge(status::router(rest_root))
        .merge(discovery);
    if let Some(scim) = crate::scim::endpoint::router(cfg, authenticator, state.backend_handle()) {
        // Every SCIM request is an access record of its client, run on one
        // connection per pool like an API request.
        inner = inner.merge(
            scim.layer(axum::middleware::from_fn(release_after_handler))
                .layer(from_fn_with_state(
                    state.clone(),
                    crate::system_log::middleware::middleware,
                ))
                .layer(from_fn_with_state(
                    state.backend_handle(),
                    crate::binding_changes::middleware,
                ))
                .layer(axum::middleware::from_fn(one_connection_per_request)),
        );
    }

    if let Some(feed) =
        crate::extensions::pmir::router(cfg, authenticator, state.backend_handle(), state.clone())
    {
        // NOTE: PMIR 1.6.0 §2:3.93.5, the Registry authenticates by IUA; each message is an
        // access record of its client, run on one connection per pool like an API request.
        inner = inner.merge(feed);
    }

    match cfg.api.openapi_ui {
        AccessLevel::Off => {}
        AccessLevel::Public => inner = inner.merge(openapi::swagger_router(cfg)),
        level @ (AccessLevel::Private | AccessLevel::AdminOnly) => {
            // `route_layer`, never `layer`: a layer also wraps the fallback, so
            // every unmatched path outside the API would answer the guard's
            // `401` instead of `404`.
            inner = inner.merge(openapi::swagger_router(cfg).route_layer(from_fn_with_state(
                management::guard::AccessGuard {
                    authenticator: Arc::clone(authenticator),
                    rbac: management_rbac(state),
                    level,
                },
                management::guard::access_middleware,
            )));
        }
    }
    inner
}

/// Returns the RBAC rules the management `AdminOnly` gate applies: the live
/// handle's rule set, or a disabled one when no RBAC gate is wired, where being
/// authenticated is enough.
fn management_rbac(state: &AppState) -> ferroehr::config::authz::RbacConfig {
    state
        .authz()
        .as_deref()
        .and_then(|h| h.rbac_rules().cloned())
        .unwrap_or_else(|| ferroehr::config::authz::RbacConfig {
            enabled: false,
            ..ferroehr::config::authz::RbacConfig::default()
        })
}

/// Builds the standalone management application for separate-port mode, with
/// a request timeout that fits the longest flamegraph window and its render.
pub fn management_router(state: &AppState, authenticator: Arc<Authenticator>) -> Router {
    let observability = state.observability();
    let health = Health::new(
        observability.health.clone(),
        observability.lifecycle.clone(),
    );
    let routes = management::router(ManagementState::from_app_state(
        state,
        authenticator,
        management_rbac(state),
    ))
    .layer(from_fn_with_state(FhirBase::default(), problem::finish));
    let server = &state.config().server;
    let section = ServerSection {
        request_timeout: management::flamegraph::own_listener_timeout(
            server.request_timeout,
            observability.management.profiling,
        ),
        ..server.clone()
    };
    normalized(stack::app(
        routes,
        health,
        &section,
        stack_policy(observability, FhirBase::default()),
    ))
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use http::StatusCode;

    use ferrohealth_server::request_id::RequestIds;

    use super::{panic_body, refusal_body};
    use crate::overview::problem::{BASE, FhirBase};

    const ID: &str = "0190a6f3-7c1e-7d7a-9f43-1c5b8a2e4d10";
    const CLIENT_ID: &str = "7d2c41e8-93b0-4f6a-8e15-c0a9b3d7e254";

    /// The ids of an exchange whose client sent `X-Request-Id: CLIENT_ID`.
    fn ids() -> RequestIds<'static> {
        RequestIds::new(ID, Some(CLIENT_ID))
    }

    /// A panicked handler renders the problem details every other error path
    /// emits (never a bare status), and nothing of the request reaches it:
    /// the `instance` is the server's id, never the one the client sent.
    #[tokio::test]
    async fn the_panic_body_is_a_problem() {
        let uri: http::Uri = "/ferroehr/rest/openehr/v1/ehr/Qz7sentinel".parse().unwrap();
        let resp = panic_body(FhirBase::of("/ferroehr/rest"))(&uri, ids());
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            resp.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/problem+json"
        );
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["type"], "about:blank");
        assert_eq!(body["title"], "Internal Server Error");
        assert_eq!(body["status"], 500);
        assert_eq!(body["instance"], format!("urn:uuid:{ID}"));
        assert!(!body.to_string().contains("Qz7sentinel"), "{body}");
    }

    /// Each refusal the stack writes keeps its status and carries the reason
    /// as the problem's detail; the availability refusals are FerroEHR types,
    /// and the `instance` is the server's id.
    #[tokio::test]
    async fn a_refusal_is_a_problem_with_its_status() {
        let uri: http::Uri = "/ferroehr/rest/openehr/v1/ehr".parse().unwrap();
        for (status, kind) in [
            (StatusCode::REQUEST_TIMEOUT, "about:blank".to_owned()),
            (StatusCode::PAYLOAD_TOO_LARGE, "about:blank".to_owned()),
            (StatusCode::TOO_MANY_REQUESTS, format!("{BASE}rate-limited")),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("{BASE}unavailable"),
            ),
        ] {
            let resp = refusal_body(FhirBase::default())(&uri, ids(), status, "the reason");
            assert_eq!(resp.status(), status);
            let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["type"], kind.as_str(), "{status}");
            assert_eq!(body["status"], status.as_u16(), "{status}");
            assert_eq!(body["detail"], "the reason");
            assert_eq!(body["instance"], format!("urn:uuid:{ID}"), "{status}");
        }
    }

    /// Under the FHIR base a stack refusal is an `OperationOutcome` (FHIR R4
    /// `http.html`).
    #[cfg(feature = "fhir")]
    #[tokio::test]
    async fn a_refusal_under_the_fhir_base_is_an_operation_outcome() {
        let uri: http::Uri = "/ferroehr/rest/fhir/r4/AuditEvent".parse().unwrap();
        let resp = refusal_body(FhirBase::of("/ferroehr/rest"))(
            &uri,
            ids(),
            StatusCode::REQUEST_TIMEOUT,
            "the reason",
        );
        assert_eq!(resp.status(), StatusCode::REQUEST_TIMEOUT);
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["resourceType"], "OperationOutcome");
    }

    /// The REST stack records the admission's refusals on the telemetry's
    /// meter, so `/metrics` shows them beside the request log's series.
    #[tokio::test]
    async fn the_stack_records_the_admission_on_the_telemetry_meter() {
        use std::num::NonZeroUsize;
        use std::sync::Arc;

        use axum::Router;
        use axum::routing::get;
        use ferrohealth_health::lifecycle::Lifecycle;
        use ferrohealth_health::registry::Registry;
        use ferrohealth_server::health::Health;
        use ferrohealth_server::section::ServerSection;
        use ferrohealth_telemetry::section::TelemetrySection;
        use ferrohealth_telemetry::telemetry::{Service, Telemetry};
        use tower::ServiceExt as _;

        use super::stack_policy;
        use crate::extensions::management::Observability;

        let telemetry = Arc::new(
            Telemetry::new(
                &TelemetrySection::default(),
                Service::new(ferroehr::telemetry::SERVICE, "test"),
            )
            .expect("the telemetry builds"),
        );
        let observability = Observability {
            telemetry: Some(Arc::clone(&telemetry)),
            ..Observability::default()
        };
        let section = ServerSection {
            max_concurrent_requests: NonZeroUsize::MIN,
            max_waiting_requests: 0,
            ..ServerSection::default()
        };
        let entered = Arc::new(tokio::sync::Notify::new());
        let signal = Arc::clone(&entered);
        let routes = Router::new().route(
            "/hold",
            get(move || {
                let signal = Arc::clone(&signal);
                async move {
                    signal.notify_one();
                    std::future::pending::<&'static str>().await
                }
            }),
        );
        let app = ferrohealth_server::stack::app(
            routes,
            Health::new(Registry::default(), Lifecycle::default()),
            &section,
            stack_policy(&observability, FhirBase::default()),
        );
        let get = |path: &str| {
            http::Request::get(path)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let held = tokio::spawn(app.clone().oneshot(get("/hold")));
        entered.notified().await;
        let refused = app.oneshot(get("/hold")).await.unwrap();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        held.abort();
        let exposition = telemetry.render_prometheus().unwrap();
        assert!(
            exposition.lines().any(|line| {
                line.starts_with("ferrohealth_server_admission_refusals_total{")
                    && line.contains("ferrohealth_server_admission_reason=\"queue_full\"")
                    && line.ends_with(" 1")
            }),
            "{exposition}"
        );
    }

    /// A handler that outruns the request timeout is answered `503` as a
    /// problem (RFC 9110 §15.6.4, RFC 9457), never `408`, which tells a
    /// client it may repeat a write the handler may already have made.
    #[tokio::test]
    async fn a_slow_handler_is_a_503_problem() {
        use axum::Router;
        use axum::routing::get;
        use ferrohealth_health::lifecycle::Lifecycle;
        use ferrohealth_health::registry::Registry;
        use ferrohealth_server::health::Health;
        use ferrohealth_server::section::ServerSection;
        use tower::ServiceExt as _;

        use super::stack_policy;
        use crate::extensions::management::Observability;

        let section = ServerSection {
            request_timeout: ferrohealth_config::units::Duration::from_millis(50),
            ..ServerSection::default()
        };
        let routes = Router::new().route("/slow", get(std::future::pending::<&'static str>));
        let app = ferrohealth_server::stack::app(
            routes,
            Health::new(Registry::default(), Lifecycle::default()),
            &section,
            stack_policy(&Observability::default(), FhirBase::default()),
        );
        let resp = app
            .oneshot(
                http::Request::get("/slow")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            resp.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/problem+json"
        );
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["status"], 503);
        assert_eq!(body["detail"], ferrohealth_server::refusal::TIMEOUT);
    }

    /// A FerroEHR refusal takes the server's request id as its `instance`
    /// from the stack, with the details a request preferring the
    /// representation receives; under the FHIR base it stays an
    /// `OperationOutcome`.
    #[tokio::test]
    async fn a_refusal_takes_its_instance_from_the_stack() {
        use axum::Router;
        use axum::middleware::from_fn_with_state;
        use axum::routing::get;
        use ferrohealth_health::lifecycle::Lifecycle;
        use ferrohealth_health::registry::Registry;
        use ferrohealth_server::health::Health;
        use ferrohealth_server::section::ServerSection;
        use tower::ServiceExt as _;

        use super::stack_policy;
        use crate::extensions::management::Observability;
        use crate::overview::problem::{Detail, Kind, Refused, Violation, finish};

        let refused = || async {
            Refused::of(Kind::ValidationFailed, "the content fails validation")
                .with_detail(Detail::Errors(vec![Violation {
                    path: "/a".to_owned(),
                    detail: "b".to_owned(),
                }]))
                .into_response()
        };
        let fhir = FhirBase::of("/ferroehr/rest");
        let routes = Router::new()
            .route("/ferroehr/rest/openehr/v1/ehr", get(refused))
            .route("/ferroehr/rest/fhir/r4/AuditEvent", get(refused))
            .layer(from_fn_with_state(fhir.clone(), finish));
        let app = ferrohealth_server::stack::app(
            routes,
            Health::new(Registry::default(), Lifecycle::default()),
            &ServerSection::default(),
            stack_policy(&Observability::default(), fhir),
        );
        let resp = app
            .clone()
            .oneshot(
                http::Request::get("/ferroehr/rest/openehr/v1/ehr")
                    .header("prefer", "return=representation")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let id = resp.headers()["x-request-id"].to_str().unwrap().to_owned();
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["instance"], format!("urn:uuid:{id}"), "{body}");
        assert_eq!(body["type"], format!("{BASE}validation-failed"));
        assert_eq!(
            body["errors"],
            serde_json::json!([{"path": "/a", "detail": "b"}])
        );
        if cfg!(feature = "fhir") {
            let resp = app
                .oneshot(
                    http::Request::get("/ferroehr/rest/fhir/r4/AuditEvent")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["resourceType"], "OperationOutcome", "{body}");
        }
    }
}
