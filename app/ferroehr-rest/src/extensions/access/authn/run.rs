// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The authenticated request run: the credential verified once, then the
//! caller bound, granted, gated and served, and a bodiless `GET`, an AQL
//! `POST` or a clinical commit run as a ride that may run once more from the
//! binding on (#6320, #6838). No openEHR spec governs the order: our own
//! design.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use ferroehr::aql::sql::composition_reads::CompositionReads;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::system_log::event::ActorAuthentication;
use ferroehr::telemetry::stage::{self, Stage};
use ferrohealth_smart::resource::Access;

use super::{
    AuthLayer, Authenticated, Principal, gates, grants, portal, purpose, record, refusal, scope,
    trc,
};
use gates::patient_data_refusal;

/// The authentication and RBAC middleware, attached to the API router; the
/// public endpoints are mounted outside it.
///
/// A request that may ride (#6320) and one that may not each run in an
/// allocation of their own size: the state of a ride never enlarges the
/// request that cannot ride.
pub(crate) fn middleware(
    State(layer): State<AuthLayer>,
    req: Request,
    next: Next,
) -> std::pin::Pin<Box<dyn Future<Output = Response> + Send>> {
    let bodiless = axum::body::HttpBody::size_hint(req.body()).exact() == Some(0);
    let enabled = layer.authenticator.enabled();
    if enabled && req.method() == http::Method::GET && bodiless {
        return Box::pin(riding(layer, req, None, false, next));
    }
    let ride = enabled
        .then(|| {
            layer.rides.admits(
                req.method(),
                req.extensions()
                    .get::<MatchedPath>()
                    .map(MatchedPath::as_str),
            )
        })
        .flatten();
    match ride {
        Some(writes) => Box::pin(riding_body(layer, req, writes, next)),
        None => Box::pin(served(layer, req, next)),
    }
}

/// The operations whose `POST` may ride (#6320): the AQL executions, reads
/// whose query travels as the body.
const POST_RIDES: [&str; 3] = [
    "query_execute_adhoc_query_body",
    "query_execute_stored_query_body",
    "query_execute_stored_query_version_body",
];

/// The writes that may ride (#6838, #7104): each one's gate read, or the
/// stored query's own statement, selects the party store's revisions, judged
/// before its transaction commits.
const WRITE_RIDES: [&str; 12] = [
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
    "definition_query_store.yaml",
    "definition_query_version_store.yaml",
];

/// The routes of [`POST_RIDES`] and [`WRITE_RIDES`] under a deployment's
/// openEHR base path, by method and template, matched against a request's
/// method and `MatchedPath`, each with whether it may commit.
#[derive(Debug, Default)]
pub(crate) struct Rides {
    routes: Vec<(http::Method, String, bool)>,
}

impl Rides {
    /// The routes of the API mounted in `namespaces`.
    pub(crate) fn new(namespaces: &crate::api::Namespaces) -> Self {
        // NOTE: our own design (#6320, #6838), a request with a body rides only when its operation
        // is named in POST_RIDES or WRITE_RIDES, so a route added later stays off until named there.
        let reads = openehr_its::rest::generated::query::ROUTES
            .iter()
            .filter(|(method, _, op)| *method == "POST" && POST_RIDES.contains(op))
            .map(|route| (route, false));
        let writes = openehr_its::rest::generated::ehr::ROUTES
            .iter()
            .chain(openehr_its::rest::generated::definition::ROUTES)
            .filter(|(_, _, op)| WRITE_RIDES.contains(op))
            .map(|route| (route, true));
        let routes = reads
            .chain(writes)
            .filter_map(|((method, path, _), writes)| {
                let method = http::Method::from_bytes(method.as_bytes()).ok()?;
                let template =
                    format!("{}{}", namespaces.openehr, crate::api::normalize_path(path));
                Some((method, template, writes))
            })
            .collect();
        Self { routes }
    }

    /// Whether a `method` request to the route template `matched` may ride,
    /// and if so whether it may commit.
    fn admits(&self, method: &http::Method, matched: Option<&str>) -> Option<bool> {
        let matched = matched?;
        self.routes
            .iter()
            .find(|(held, template, _)| held == method && template == matched)
            .map(|(_, _, writes)| *writes)
    }
}

/// The request `req` authenticated and served once.
async fn served(layer: AuthLayer, req: Request, mut next: Next) -> Response {
    let auth = &layer.authenticator;
    if !auth.enabled() {
        let scope = ferroehr::request_scope::RequestScope::current()
            .without_caller()
            .with_composition_reads(CompositionReads::Every);
        return ferroehr::request_scope::run(scope, next.run(req)).await;
    }
    // Each part of the request is moved into the run before it is awaited, so this future keeps
    // no second copy of any.
    let run = {
        let (parts, body) = req.into_parts();
        let access = match stage::instrument(Stage::Verify, auth.verify(&parts)).await {
            Ok(access) => access,
            Err(e) => return refusal::refusal_of(auth, &parts.headers, &e),
        };
        decided(&layer, access, Request::from_parts(parts, body), &mut next)
    };
    run.await
}

/// The AQL `POST` or the commit `req` as a ride ([`riding`]) that `writes`
/// when it may commit, its body taken back as the bytes the body limit
/// buffered it into, which the rerun reads again.
async fn riding_body(layer: AuthLayer, req: Request, writes: bool, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = match stage::instrument(Stage::Copies, buffered(body)).await {
        Ok(bytes) => bytes,
        Err(refusal) => return *refusal,
    };
    let again = {
        let _copies = stage::enter(Stage::Copies);
        bytes.clone()
    };
    riding(
        layer,
        Request::from_parts(parts, Body::from(bytes)),
        Some(again),
        writes,
        next,
    )
    .await
}

/// `body` as the bytes `crate::limits::middleware` buffered it into, one
/// chunk taken back by its reference count, so nothing is copied.
async fn buffered(body: Body) -> Result<Bytes, Box<Response>> {
    axum::body::to_bytes(body, usize::MAX)
        .await
        .map_err(|_unreadable| {
            // NOTE: RFC 9110 §15.5.1, as the body limit answers a body it cannot read.
            Box::new(crate::overview::error::status_error_response(
                http::StatusCode::BAD_REQUEST,
                "request body cannot be read",
            ))
        })
}

/// The bodiless `GET`, the AQL `POST` or the commit `req`, whose body `kept`
/// holds, authenticated once and, on a service whose clinical statements can
/// read the party store's revisions, served as a ride that `writes` when it
/// may commit, so it can run again whole.
async fn riding(
    layer: AuthLayer,
    req: Request,
    kept: Option<Bytes>,
    writes: bool,
    mut next: Next,
) -> Response {
    // NOTE: our own design (#6320), each step of a ride runs in an allocation of its own, so the
    // frame that waits beside a run holds only what the rerun needs.
    let auth = &layer.authenticator;
    let (parts, body) = req.into_parts();
    let access = match Box::pin(stage::instrument(Stage::Verify, auth.verify(&parts))).await {
        Ok(access) => access,
        Err(e) => return refusal::refusal_of(auth, &parts.headers, &e),
    };
    // NOTE: our own design (#6875), a ride judges its binding lookups against the snapshot the
    // lookup copy holds, so a copy never confirmed is confirmed once before it rides.
    let confirmed = stage::instrument(Stage::Ride, async {
        matches!(Box::pin(layer.service.party_door_open()).await, Ok(true))
            && layer.service.confirm_bindings().await.is_ok()
    });
    if !confirmed.await {
        drop(kept);
        return Box::pin(decided(
            &layer,
            access,
            Request::from_parts(parts, body),
            &mut next,
        ))
        .await;
    }
    // NOTE: our own design (#6320), a ride decides on the party copies as they stand, and its
    // answer leaves only once they held the store's revisions its clinical statement read.

    // NOTE: our own design (#7680), the rerun keeps the request line, the headers and what the
    // server stack put in, and is routed again, so no copy of the extension map is made.
    let again = {
        let _copies = stage::enter(Stage::Copies);
        Again::of(&parts)
    };
    let door = Some(layer.service.grants().held_snapshot());
    let bindings = Some(Arc::clone(layer.service.bindings()));
    // NOTE: our own design (#7012), the ride's access records wait until it is the answer.
    let ridden = ferroehr::party_binding::request::ride(
        door,
        bindings,
        writes,
        ferroehr::system_log::held::holding(Box::pin(decided(
            &layer,
            access.clone(),
            Request::from_parts(parts, body),
            &mut next,
        ))),
    );
    let ((resp, records), ridden) = stage::instrument(Stage::Scopes, ridden).await;
    let op = ridden.op().unwrap_or("unnamed");
    let held = stage::instrument(Stage::Ride, Box::pin(layer.service.ride_held(ridden)));
    if matches!(held.await, Ok(true)) {
        if records.is_empty() {
            return resp;
        }
        return match Box::pin(layer.service.record_events(records)).await {
            Ok(()) => resp,
            Err(error) => crate::overview::error::RestError::from(error).into_response(),
        };
    }
    // NOTE: our own design (#6320), the run the store overtook leaves nothing: its answer, its
    // access records and what it would have counted go unused (a commit wrote nothing, #6838), and
    // the request runs on the path that reads the store's revisions first.
    drop((resp, records));
    ferroehr::telemetry::access_path::count_policy_rerun(op);
    let rerun = again.request(
        kept,
        RerunOf {
            layer: layer.clone(),
            access,
        },
    );
    Box::pin(onward(&mut layer.rerun.clone(), rerun)).await
}

/// What a ride keeps to run its request once more (#7680): the request line
/// as the API router received it, every header, and what the server stack
/// above the router put in. The router builds its own extensions again when
/// the rerun is routed ([`rerun`]).
#[derive(Debug)]
struct Again {
    method: http::Method,
    uri: http::Uri,
    version: http::Version,
    headers: http::HeaderMap,
    id: Option<ferrohealth_telemetry::request_log::RequestId>,
    client: Option<ferrohealth_server::client_address::ClientAddress>,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
}

impl Again {
    /// What a rerun of the request `parts` needs.
    fn of(parts: &http::request::Parts) -> Self {
        let extensions = &parts.extensions;
        Self {
            method: parts.method.clone(),
            uri: extensions
                .get::<axum::extract::OriginalUri>()
                .map_or_else(|| parts.uri.clone(), |original| original.0.clone()),
            version: parts.version,
            headers: parts.headers.clone(),
            id: extensions.get().cloned(),
            client: extensions.get().copied(),
            peer: extensions.get().copied(),
        }
    }

    /// The rerun's request, with the body `kept` and what decides it again,
    /// `rerun`.
    fn request(self, kept: Option<Bytes>, rerun: RerunOf) -> Request {
        let mut req = Request::new(kept.map_or_else(Body::empty, Body::from));
        *req.method_mut() = self.method;
        *req.uri_mut() = self.uri;
        *req.version_mut() = self.version;
        *req.headers_mut() = self.headers;
        let extensions = req.extensions_mut();
        if let Some(id) = self.id {
            extensions.insert(id);
        }
        if let Some(client) = self.client {
            extensions.insert(client);
        }
        if let Some(peer) = self.peer {
            extensions.insert(peer);
        }
        extensions.insert(rerun);
        req
    }
}

/// What a rerun is decided again by: the layer and the verified caller of
/// the ride the store overtook.
#[derive(Clone)]
pub(crate) struct RerunOf {
    layer: AuthLayer,
    access: Access,
}

/// The layer of the router a ride's rerun is routed through (#7680): it
/// decides the routed request again on the path that reads the party store
/// first, in place of the authentication a first run passes. A request that
/// is no rerun is answered `500`, since only a ride sends one here.
pub(crate) async fn rerun(mut req: Request, mut next: Next) -> Response {
    let Some(RerunOf { layer, access }) = req.extensions_mut().remove::<RerunOf>() else {
        return crate::overview::error::status_error_response(
            http::StatusCode::INTERNAL_SERVER_ERROR,
            "a request reached the rerun router without a ride",
        );
    };
    Box::pin(decided(&layer, access, req, &mut next)).await
}

/// The request of the verified `access` bound, granted, gated and served:
/// everything of it that rests on the party copies.
async fn decided<S>(layer: &AuthLayer, access: Access, mut req: Request, next: &mut S) -> Response
where
    S: tower::Service<Request, Response = Response, Error = std::convert::Infallible>,
{
    let (auth, live) = (&layer.authenticator, layer.service.grants());
    match stage::instrument(Stage::Bind, auth.bind(access)).await {
        Ok(Authenticated { principal, fresh }) => {
            let resolved = grants::resolve(live, &principal, Some(&auth.deployment));
            let granted = match stage::instrument(Stage::Bind, resolved).await {
                Ok(granted) => granted,
                Err(e) => return refusal::response(auth, req.headers(), &e),
            };
            let bound = {
                let _bind = stage::enter(Stage::Bind);
                grants::bound(layer, principal, &granted, req.headers())
            };
            let mut principal = match bound {
                Ok(principal) => principal,
                Err(refusal) => return *refusal,
            };
            let mismatch = {
                let _gates = stage::enter(Stage::Gates);
                purpose::mismatch(layer, &principal, &req)
            };
            if let Some(refusal) = mismatch {
                return refusal;
            }
            let context = trc::patient_context(layer, &mut principal, &req);
            if let Some(refusal) = stage::instrument(Stage::Gates, context).await {
                return refusal;
            }
            let (principal, actor) = {
                let _gates = stage::enter(Stage::Gates);
                let (principal, actor) = match judged(layer, &req, principal, &granted) {
                    Ok(judged) => judged,
                    Err(refusal) => return *refusal,
                };
                crate::system_log::written::learn_actor(&actor);
                (principal, actor)
            };
            let patient = gates::patient_person(layer, &req, &principal);
            let patient = stage::instrument(Stage::Gates, patient).await;
            let principal = Arc::new(principal);
            req.extensions_mut().insert(Arc::clone(&principal));
            let committer = portal::committer(auth, &principal, &granted, patient);
            let (committer, patient) = match stage::instrument(Stage::Committer, committer).await {
                Ok(committer) => committer,
                Err(e) => return refusal::response(auth, req.headers(), &e),
            };
            let binding = {
                let _committer = stage::enter(Stage::Committer);
                record::of_request(&principal, &committer, &granted, Some(auth))
            };
            // NOTE: our own design (#3239, #7138), the roles ride beside the committer identity in
            // the one request scope, so a record the service layer emits by itself carries them too.
            let admitted = scope::Admitted {
                principal: Arc::clone(&principal),
                committer,
                binding,
                patient,
                granted,
            };
            let scoped = Box::pin(scope::run(live, admitted, onward(next, req)));
            let mut resp = stage::instrument(Stage::Scopes, scoped).await;
            // The outer ATNA audit layer cannot observe request-extension
            // mutations, so the principal is republished onto the response.
            resp.extensions_mut().insert(principal);
            resp.extensions_mut().insert(actor);
            {
                let _finish = stage::enter(Stage::Finish);
                gates::finish(auth, &mut resp, fresh);
            }
            resp
        }
        Err(e) => refusal::refusal_of(auth, req.headers(), &e),
    }
}

/// The gates `principal`, holding `granted`, passes for `req` after its
/// binding: the served methods, the patient-data gate, RBAC and SMART scopes,
/// with how the person authenticated; the refusal of the first gate it fails.
fn judged(
    layer: &AuthLayer,
    req: &Request,
    mut principal: Principal,
    granted: &ferroehr::party_binding::grants::capabilities::Capabilities,
) -> Result<(Principal, ActorAuthentication), Box<Response>> {
    // NOTE: RFC 9110 §15.5.6; whether a method is served is the
    // resource's property, so no grant changes the `405`.
    if let Some(mut refusal) = layer.served.refusal(
        req.method(),
        req.extensions()
            .get::<MatchedPath>()
            .map(MatchedPath::as_str),
    ) {
        refusal.extensions_mut().insert(Arc::new(principal));
        return Err(Box::new(refusal));
    }
    // NOTE: our own design (#5754), the gates above add grants and extensions to
    // the caller and never change its issuer, client or party, so `granted` holds.
    // NOTE: master08 §Resource Scopes, a `system/aql-*` grant reaches every
    // query, so it counts only for a client the CDR grants `query_system_wide`.
    principal.honoured.backend = grants::client_holds(granted, Operation::QuerySystemWide);
    // How the person authenticated is judged before what they may do:
    // a step-up refusal is an authentication outcome (RFC 9470 §3).
    let actor = match layer.patient_data.as_deref() {
        None => ActorAuthentication::default(),
        Some(gate) => {
            let matched = req
                .extensions()
                .get::<MatchedPath>()
                .map(MatchedPath::as_str);
            match gate.judge(&principal, matched) {
                Ok(actor) => actor,
                Err((refusal, actor)) => {
                    return Err(Box::new(patient_data_refusal(
                        gate, &principal, refusal, actor,
                    )));
                }
            }
        }
    };
    if let Some(mut refusal) = gates::rbac_refusal(layer, req, &principal) {
        refusal.extensions_mut().insert(actor);
        return Err(Box::new(refusal));
    }
    if let Some(mut refusal) = gates::smart_refusal(layer, req, &principal, granted) {
        refusal.extensions_mut().insert(actor);
        return Err(Box::new(refusal));
    }
    Ok((principal, actor))
}

/// The rest of the stack run on `req`, through `next` without spending it,
/// so a ride's rerun takes the same `next` (#6320).
async fn onward<S>(next: &mut S, req: Request) -> Response
where
    S: tower::Service<Request, Response = Response, Error = std::convert::Infallible>,
{
    let ready = match std::future::poll_fn(|cx| next.poll_ready(cx)).await {
        Ok(()) => next,
        Err(never) => match never {},
    };
    match stage::instrument(Stage::Below, tower::Service::call(ready, req)).await {
        Ok(resp) => resp,
        Err(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of every `POST` route the API mounts, only the three AQL executions
    /// ride as reads, and of every `POST`, `PUT` and `DELETE` route only the
    /// writes of `WRITE_RIDES` (the clinical commits, the EHR creates and the
    /// stored query stores) ride as commits, so a route added later does not
    /// (#6320, #6838, #7104).
    #[test]
    fn only_the_aql_executions_and_the_clinical_commits_ride() {
        let namespaces = crate::api::Namespaces::of(&ferroehr::config::rest::ApiConfig::default());
        let rides = Rides::new(&namespaces);
        let doc = crate::api::api_doc(&namespaces);
        let mut reads: Vec<&str> = Vec::new();
        let mut writes: Vec<&str> = Vec::new();
        let mut routes = 0;
        for (path, item) in &doc.paths.paths {
            for (method, operation) in [
                (http::Method::POST, item.post.as_ref()),
                (http::Method::PUT, item.put.as_ref()),
                (http::Method::DELETE, item.delete.as_ref()),
            ] {
                let Some(operation) = operation else {
                    continue;
                };
                routes += 1;
                let op = operation.operation_id.as_deref().unwrap_or_default();
                let commits = path.starts_with(&namespaces.openehr)
                    && (path.contains("/ehr") || path.contains("/definition/query/"))
                    && WRITE_RIDES.contains(&op);
                let expected = if method == http::Method::POST && POST_RIDES.contains(&op) {
                    Some(false)
                } else if commits {
                    Some(true)
                } else {
                    None
                };
                assert_eq!(
                    rides.admits(&method, Some(path.as_str())),
                    expected,
                    "{method} {path} ({op})"
                );
                match expected {
                    Some(false) => reads.push(op),
                    Some(true) => writes.push(op),
                    None => {}
                }
            }
        }
        reads.sort_unstable();
        let mut expected = POST_RIDES.to_vec();
        expected.sort_unstable();
        assert_eq!(reads, expected, "each AQL execution rides, and only those");
        writes.sort_unstable();
        let mut expected = WRITE_RIDES.to_vec();
        expected.sort_unstable();
        assert_eq!(
            writes, expected,
            "each clinical commit rides, and only those"
        );
        assert!(
            routes > POST_RIDES.len() + WRITE_RIDES.len(),
            "the walk saw the other routes"
        );
        assert!(
            rides.admits(&http::Method::POST, None).is_none(),
            "an unmatched request never rides"
        );
    }

    /// The rerun of a `POST` ride reads the very bytes the body limit
    /// buffered, taken back by reference and never copied (#6320).
    #[tokio::test]
    async fn the_rerun_reads_the_same_bytes() {
        let sent = Bytes::from_static(b"{\"q\":\"SELECT e/ehr_id/value FROM EHR e\"}");
        let taken = buffered(Body::from(sent.clone()))
            .await
            .expect("an in-memory body reads");
        assert_eq!(taken, sent);
        assert_eq!(
            taken.as_ptr(),
            sent.as_ptr(),
            "the bytes are shared, not copied"
        );
        let rerun = axum::body::to_bytes(Body::from(taken.clone()), usize::MAX)
            .await
            .expect("the rerun's body reads");
        assert_eq!(
            rerun.as_ptr(),
            sent.as_ptr(),
            "the rerun reads the same bytes"
        );
    }
}
