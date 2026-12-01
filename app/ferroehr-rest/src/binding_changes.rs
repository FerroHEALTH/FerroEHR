// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A request whose own commit changed the binding side table drops this
//! replica's copy of the bound `PERSON`s' names before it answers
//! ([`ferroehr::party_binding::live`]), so a rename holds on the next request
//! here whatever the delay of its notification; that request reads the moved
//! binding revision, so a deprovisioned key refuses at once. It answers only
//! once the access fences of its change hold (#6851), so no commit decided
//! before the change lands after the answer. No openEHR spec governs
//! resolving a login to a party: our own design (#5771, #6403).

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use ferroehr::service::FerroEhrService;

/// Runs the request, then drops the held names when its commit changed the
/// side table, and answers once the access fences of the change hold.
pub(crate) async fn middleware(
    State(service): State<Arc<FerroEhrService>>,
    request: Request,
    next: Next,
) -> Response {
    let writes = !request.method().is_safe();
    let ((response, changed), fence) =
        ferroehr::party_binding::fence::tracking(ferroehr::party_binding::request::scope(
            writes,
            ferroehr::party_binding::live::tracking(next.run(request)),
        ))
        .await;
    if changed {
        service.bindings().forget_names();
    }
    fenced(&service, fence, response).await
}

/// `response`, once the access fences of the request's change hold when it
/// `changed` binding rows ([`FerroEhrService::answer_fences`]); a retryable
/// `503` when they cannot be made to hold in time.
pub(crate) async fn fenced(
    service: &FerroEhrService,
    changed: bool,
    response: Response,
) -> Response {
    if !changed {
        return response;
    }
    match service.answer_fences().await {
        Ok(()) => response,
        Err(error) => {
            tracing::warn!(
                error = %ferroehr::error::ErrorChain::new(&error),
                "a party change is stored and its access fences do not hold yet"
            );
            axum::response::IntoResponse::into_response(crate::overview::error::RestError::from(
                error,
            ))
        }
    }
}
