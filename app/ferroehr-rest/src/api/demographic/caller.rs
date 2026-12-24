// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who the caller is to this server (#8238), **our own extension**.
//!
//! `GET {extensions}/access/caller` answers the party the server writes for
//! the caller as the committer of a change and fills in for the placeholder
//! composer: a professional's `PARTY_IDENTIFIED` with their `PERSON` in
//! `external_ref`, its name and their login. A client shows it and states it as
//! `COMPOSITION.composer`, so the name in a token never stands for the person.
//! It tells a caller about themself alone, so any authenticated caller reads
//! it ([`crate::extensions::access::authz`]). No openEHR ITS-REST operation
//! governs it.

use axum::response::Response;
use http::StatusCode;
use openehr_rm::prelude::PartyProxy;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::state::AppState;

/// The caller route, mounted on the extension surface.
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(access_caller))
}

guarded_handler! {
    /// Who the caller is to this server (`GET /access/caller`).
    ///
    /// **Our own extension, no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        get,
        path = "/access/caller",
        tag = "audit",
        responses(
            (status = 200, description = "`party`: the PARTY_PROXY the server writes for the \
                                          caller as the committer of a change, null for a \
                                          caller it knows by their login alone.",
             body = serde_json::Value),
            (status = 401, description = "No valid credential.", body = serde_json::Value)
        )
    )]
    access_caller => |_state, parts| async move { Ok(run(&parts)) }
}

/// The answer: the party of the caller.
#[derive(serde::Serialize)]
struct Caller {
    /// The party, `None` for a caller the server knows by their login alone.
    party: Option<PartyProxy>,
}

fn run(parts: &RequestParts) -> Response {
    let caller = Caller {
        party: ferroehr::versioning::committer::known_caller(),
    };
    negotiate::body::respond(&parts.headers, StatusCode::OK, &caller)
}
