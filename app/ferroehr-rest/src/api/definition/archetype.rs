// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The upload of an ADL 1.4 archetype, **our own extension**.
//!
//! No openEHR ITS-REST operation governs it: the released Definition API
//! provisions operational templates only. What the route stores is what
//! [`conversion`](super::conversion) converts to ADL 2.

use axum::response::Response;
use http::StatusCode;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::refusals::NoCredential;
use crate::api::{RequestParts, guarded_handler};
use crate::extensions::access::pep::CredentialScope;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;

/// The archetype upload as a native `utoipa-axum` router, group-relative (nested
/// under `base_path`).
pub(crate) fn archetype_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(definition_archetype_adl14_upload))
}

guarded_handler! {
    /// Store an ADL 1.4 source archetype (`POST /definition/archetype/adl1.4`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). An upload replaces an archetype with the same id or creates it, and
    /// only a valid archetype is stored: the `openehr-adl` engine judges the source
    /// **as 1.4** (ADL 1.4 `master08` §Validity Rules + the AOM 1.4 class
    /// invariants).
    #[utoipa::path(
        post, path = "/definition/archetype/adl1.4", tag = "definition-archetype",
        params(
            ("Content-Type" = Option<String>, Header,
             description = "`text/plain` — ADL 1.4 source text (the only body form \
                            this route accepts). An absent header declares nothing \
                            to refuse and reads as ADL text.",
             example = "text/plain")
        ),
        request_body(content = String, content_type = "text/plain",
                     description = "ADL 1.4 source. The `ARCHETYPE_ID` is read out \
                                    of the source's own `archetype` header — the \
                                    resource identity is the client's, never \
                                    server-assigned."),
        responses(
            (status = 201, description = "Stored. The body is the stored \
                                          `ARCHETYPE_ID`. A re-upload of an \
                                          existing id REPLACES it and answers `201` \
                                          too — the operation is \
                                          replace-or-create, so there is no \
                                          conflict branch to report. Replacing \
                                          needs the `u` of the caller's \
                                          `template-*` scope beside its `c`.",
             body = String,
             example = json!("openEHR-EHR-COMPOSITION.prescription.v1")),
            NoCredential,
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: this route \
                                          writes the definition store, so it is \
                                          refused regardless of the payload. Or an \
                                          archetype of this id is stored and the \
                                          caller's scopes cover no update of it.",
             body = serde_json::Value),
            (status = 415, description = "The request declares a `Content-Type` \
                                          other than `text/plain`; the body cannot \
                                          be processed as ADL source.",
             body = serde_json::Value),
            (status = 422, description = "The source does not parse as ADL 1.4, or \
                                          fails the ADL 1.4 / AOM 1.4 phase-1 \
                                          validity catalogue; the offending \
                                          rule-code mnemonics are carried as the \
                                          error detail.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl14_upload => archetype_adl14_upload
}

/// The `definition_archetype_adl14_upload` operation.
pub(crate) async fn archetype_adl14_upload(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    // The archetype arrives as ADL source text — the one body form of
    // this route. A payload DECLARING another media type cannot be
    // processed as ADL, so it is refused before parsing; an absent
    // `Content-Type` declares nothing to refuse.
    negotiate::require_acceptable(h, &[negotiate::WireFormat::CanonicalJson])?;
    negotiate::decode::require_text_plain(h)?;
    let adl = negotiate::decode::text_body(&parts.body)?;
    let scope = CredentialScope::current(&state);
    let stored = state.backend().upload_archetype(adl, &scope).await;
    Ok(match scope.judged(stored)? {
        Ok(archetype_id) => negotiate::body::respond(h, StatusCode::CREATED, &archetype_id),
        Err(refusal) => refusal,
    })
}
