// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The API routes as a first run and a ride's rerun are routed through them
//! (#7680). No openEHR spec governs the layering: our own design.

use axum::Router;
use axum::middleware::from_fn_with_state;
use ferrohealth_server::caller_rate::{self, CallerLimit};

use super::{caller_key, error, release_after_handler};
use crate::state::AppState;

/// The API routes under the layers that run after the caller is decided:
/// the connections returned once the handler answered and, with `limit`, the
/// per-caller limit, which a first run and its rerun share. Added before the
/// authentication layer, which in axum's outermost-last ordering puts them
/// inside: the subject the limit keys on exists only after authentication.
pub(super) fn routed(
    namespaces: &crate::api::Namespaces,
    limit: Option<CallerLimit>,
) -> Router<AppState> {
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
