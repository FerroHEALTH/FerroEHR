// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADL 1.4 / ADL 2 **archetype + artefact** wire — **our own extension**.
//!
//! No openEHR ITS-REST operation governs any route in this module: the released
//! Definition API provisions operational templates only, declaring no archetype
//! resource, generic artefact resource, count, or DELETE, for ADL 1.4 and
//! ADL 2 alike.
//!
//! Every route here is therefore excluded from ITS-REST wire conformance and
//! gates the `Adl14ArchetypeProvisioning` / `Adl2ArchetypeProvisioning`
//! capability verdicts only. The envelope mirrors the released template surface
//! — same base segment layout, same status vocabulary — so clients see one
//! consistent Definition API, but every branch is ours.
//!
//! The routes mount inside the ITS-REST API router, so the full paths are
//! `{base_path}/definition/{archetype,artefact}/…`, which keeps the auth,
//! ATNA-audit and PEP middleware stack uniform. There is no separate config
//! gate: the archetype surface lives and dies with the DEFINITION group.
//!
//! NOTE: no openEHR spec governs role semantics on an unspecified route — our
//! own design/extension. The shared authentication and RBAC layer answers before
//! any handler runs: no valid principal is `401`, the configured read-only role
//! is `403` on the writes, and the coarse operation class is `Clinical`.

use axum::response::{IntoResponse, Response};
use http::{HeaderValue, StatusCode, header};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use openehr_its::rest::runtime::ApiError;

use ferroehr::service::list::Page;

use crate::api::{RequestParts, guarded_handler};
use crate::overview::error::RestError;
use crate::state::AppState;
use crate::{negotiate, params};

/// The archetype/artefact extension routes as a native `utoipa-axum` router —
/// **no ITS-REST contract** (see the module docs). Group-relative paths
/// (nested under `base_path`); every operation runs through
/// [`guarded_dispatch`](crate::api::guarded_dispatch) onto its handler.
pub(crate) fn archetype_routes() -> OpenApiRouter<AppState> {
    // One `routes!` per PATH (the macro composes one method-router — handlers
    // in a single call must share the path; mixing paths panics at build with
    // "Overlapping method route").
    OpenApiRouter::new()
        .routes(routes!(
            definition_archetype_adl14_list,
            definition_archetype_adl14_upload
        ))
        .routes(routes!(
            definition_archetype_adl14_get,
            definition_archetype_adl14_delete
        ))
        .routes(routes!(
            definition_archetype_adl2_list,
            definition_archetype_adl2_upload
        ))
        .routes(routes!(definition_archetype_adl2_get))
        .routes(routes!(definition_archetype_adl2_count))
        .routes(routes!(definition_artefact_adl2_list))
        .routes(routes!(definition_artefact_adl2_count))
        .routes(routes!(definition_artefact_adl2_delete))
}

/// The `text/plain` media type ADL source text is exchanged in on these routes.
///
/// NOTE (no openEHR spec governs an ADL-source media type — our own
/// design/extension): ADL 1.4 source is a plain-text serialization (AM ADL 1.4
/// `ADL2/master02-overview.adoc` — ADL is "a formal language for expressing
/// archetypes"), and the released Definition API never puts an archetype on the
/// wire, so no registered openEHR media type exists for it. `text/plain` is the
/// truthful declaration for an opaque UTF-8 text artefact.
const ADL_TEXT: &str = "text/plain; charset=utf-8";

// ── ADL 1.4 archetypes ───────────────────────────────────────────────────────

guarded_handler! {
    /// List the stored ADL 1.4 source archetypes
    /// (`GET /definition/archetype/adl1.4`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). The cursor is `offset` / `fetch`, the released template list's own
    /// parameter names.
    #[utoipa::path(
        get, path = "/definition/archetype/adl1.4", tag = "definition-archetype",
        params(
            ("offset" = Option<u64>, Query,
             description = "0-based offset into the id list (absent = from the \
                            first item). Extension route — not a released wire \
                            parameter.",
             example = 0),
            ("fetch" = Option<u64>, Query,
             description = "Number of ids to return from `offset` \
                            (absent or `0` = all).",
             example = 20)
        ),
        responses(
            (status = 200, description = "The stored ADL 1.4 `ARCHETYPE_ID`s, \
                                          ascending. An empty store answers `200` \
                                          with `[]` — an empty collection is a \
                                          successful read, not a `404`.",
             body = Vec<String>,
             example = json!(["openEHR-EHR-COMPOSITION.prescription.v1"])),
            (status = 400, description = "`offset`/`fetch` is not a non-negative \
                                          integer.", body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal). Refused before the store is \
                                          read.", body = serde_json::Value),
            (status = 406, description = "The `Accept` header cannot be satisfied: \
                                          an id list has no canonical-XML or \
                                          Simplified representation, so it is \
                                          served as `application/json` only.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl14_list => archetype_adl14_list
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
                                          conflict branch to report.",
             body = String,
             headers(
                 ("Location" = String,
                  description = "`<base_path>/definition/archetype/adl1.4/<archetype_id>` \
                                 — the URL of the stored archetype. Extension \
                                 route: the convention is borrowed from the \
                                 overview's §Location rule, not inherited from it.")
             ),
             example = json!("openEHR-EHR-COMPOSITION.prescription.v1")),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal). Refused before the body is \
                                          read.", body = serde_json::Value),
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: this route \
                                          writes the definition store, so it is \
                                          refused regardless of the payload.",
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

guarded_handler! {
    /// Retrieve one ADL 1.4 source archetype
    /// (`GET /definition/archetype/adl1.4/{archetype_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). The `200`-vs-`404` of this read also answers whether the archetype
    /// exists.
    #[utoipa::path(
        get, path = "/definition/archetype/adl1.4/{archetype_id}", tag = "definition-archetype",
        params(
            ("archetype_id" = String, Path,
             description = "The `ARCHETYPE_ID`. Matched case-insensitively — BASE \
                            `master05` §\"Composite Identifiers and Case\": two \
                            identifiers \"identical apart from case … identify the \
                            same thing\".",
             example = "openEHR-EHR-COMPOSITION.prescription.v1")
        ),
        responses(
            (status = 200, description = "The stored ADL 1.4 source, byte-for-byte \
                                          as uploaded, as `text/plain`.",
             body = String,
             content_type = "text/plain"),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 404, description = "No archetype with that id. This is also \
                                          the answer for a syntactically malformed \
                                          `ARCHETYPE_ID`: the store key is an \
                                          opaque, case-insensitively matched \
                                          string with no syntactic gate on the \
                                          read path, so an unparseable id is \
                                          simply an id nothing is stored under.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl14_get => archetype_adl14_get
}

guarded_handler! {
    /// Delete one ADL 1.4 source archetype
    /// (`DELETE /definition/archetype/adl1.4/{archetype_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). This is a definition-store
    /// removal, not a clinical delete: no VERSION is produced, so the success is a
    /// bodyless `204`.
    #[utoipa::path(
        delete, path = "/definition/archetype/adl1.4/{archetype_id}", tag = "definition-archetype",
        params(
            ("archetype_id" = String, Path,
             description = "The `ARCHETYPE_ID` (case-insensitive, per BASE \
                            `master05` §\"Composite Identifiers and Case\").",
             example = "openEHR-EHR-COMPOSITION.prescription.v1")
        ),
        responses(
            (status = 204, description = "Removed. No body — the definition store \
                                          holds no version history for source \
                                          archetypes, so nothing survives to \
                                          return."),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: this route \
                                          writes the definition store, so it is \
                                          refused before the store is touched.",
             body = serde_json::Value),
            (status = 404, description = "No archetype with that id.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl14_delete => archetype_adl14_delete
}

// ── ADL 2 archetypes + artefacts ─────────────────────────────────────────────

guarded_handler! {
    /// List the stored ADL 2 archetypes (`GET /definition/archetype/adl2`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). It lists the
    /// artefacts whose concrete AOM2 type is `AUTHORED_ARCHETYPE` (AM AOM2
    /// §Archetypes), as opposed to the templates and OPTs the released
    /// `/definition/template/adl2` list already serves.
    #[utoipa::path(
        get, path = "/definition/archetype/adl2", tag = "definition-archetype",
        params(
            ("offset" = Option<u64>, Query,
             description = "0-based offset into the id list.",
             example = 0),
            ("fetch" = Option<u64>, Query,
             description = "Number of ids to return from `offset` \
                            (absent or `0` = all).",
             example = 20)
        ),
        responses(
            (status = 200, description = "The stored `AUTHORED_ARCHETYPE` HRIDs, \
                                          ascending; `[]` on an empty store.",
             body = Vec<String>,
             example = json!(["openEHR-EHR-OBSERVATION.cnf_count.v1.0.0"])),
            (status = 400, description = "`offset`/`fetch` is not a non-negative \
                                          integer.", body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 406, description = "An id list is served as \
                                          `application/json` only.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl2_list => archetype_adl2_list
}

guarded_handler! {
    /// Count the stored ADL 2 archetypes (`GET /definition/archetype/adl2/count`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). The response body is a bare JSON number —
    /// the count IS the resource, and wrapping it in an object would invent a
    /// schema no spec defines.
    #[utoipa::path(
        get, path = "/definition/archetype/adl2/count", tag = "definition-archetype",
        responses(
            (status = 200, description = "The total number of stored \
                                          `AUTHORED_ARCHETYPE`s, as a bare JSON \
                                          number.",
             body = i64, example = json!(0)),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 406, description = "The count is served as \
                                          `application/json` only.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl2_count => archetype_adl2_count
}

guarded_handler! {
    /// Store an ADL 2 source archetype (`POST /definition/archetype/adl2`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module
    /// docs). It takes an `AUTHORED_ARCHETYPE` only (AM AOM2 §Archetypes); a
    /// template, template overlay or operational template goes to the released
    /// `/definition/template/adl2` upload. The `openehr-adl` engine judges the
    /// source as the template upload does.
    #[utoipa::path(
        post, path = "/definition/archetype/adl2", tag = "definition-archetype",
        params(
            ("Content-Type" = Option<String>, Header,
             description = "`text/plain`: ADL 2 source text (the only body form \
                            this route accepts). An absent header declares nothing \
                            to refuse and reads as ADL text.",
             example = "text/plain")
        ),
        request_body(content = String, content_type = "text/plain",
                     description = "ADL 2 source of an authored archetype. The \
                                    `ARCHETYPE_HRID` is read out of the source's \
                                    own header: the client names the resource."),
        responses(
            (status = 201, description = "Stored. The body is the stored \
                                          `ARCHETYPE_HRID`.",
             body = String,
             headers(
                 ("Location" = String,
                  description = "`<base_path>/definition/archetype/adl2/<archetype_id>`: \
                                 the URL of the stored archetype.")
             ),
             example = json!("openEHR-EHR-COMPOSITION.cnf_encounter.v1.0.0")),
            (status = 400, description = "The source does not parse as ADL 2.",
             body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal). Refused before the body is \
                                          read.", body = serde_json::Value),
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: this route \
                                          writes the definition store.",
             body = serde_json::Value),
            (status = 409, description = "An artefact with the same HRID, in any \
                                          case, is already stored. A stored ADL 2 \
                                          artefact is never replaced.",
             body = serde_json::Value),
            (status = 415, description = "The request declares a `Content-Type` \
                                          other than `text/plain`.",
             body = serde_json::Value),
            (status = 422, description = "The source is a template, template \
                                          overlay or operational template, which \
                                          this route does not store, or it fails \
                                          the AOM2 validity rules (the rule codes \
                                          are carried as the violations).",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl2_upload => archetype_adl2_upload
}

guarded_handler! {
    /// Retrieve one ADL 2 source archetype
    /// (`GET /definition/archetype/adl2/{archetype_id}`).
    ///
    /// **Our own extension: no ITS-REST operation governs this** (module
    /// docs). It serves authored archetypes only; a template's source is read
    /// from the released `/definition/template/adl2/{template_id}`.
    #[utoipa::path(
        get, path = "/definition/archetype/adl2/{archetype_id}", tag = "definition-archetype",
        params(
            ("archetype_id" = String, Path,
             description = "The full `ARCHETYPE_HRID`. Matched case-insensitively: \
                            BASE `master05` §\"Composite Identifiers and Case\".",
             example = "openEHR-EHR-COMPOSITION.cnf_encounter.v1.0.0")
        ),
        responses(
            (status = 200, description = "The stored ADL 2 source, byte-for-byte \
                                          as uploaded, as `text/plain`.",
             body = String,
             content_type = "text/plain"),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 404, description = "No archetype with that HRID; a template's \
                                          HRID is no archetype's either.",
             body = serde_json::Value)
        )
    )]
    definition_archetype_adl2_get => archetype_adl2_get
}

guarded_handler! {
    /// List every stored ADL 2 artefact (`GET /definition/artefact/adl2`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). It lists the whole
    /// AOM2 artefact union (archetypes + templates + OPTs), which no released route
    /// exposes: `/definition/template/adl2` lists templates only.
    #[utoipa::path(
        get, path = "/definition/artefact/adl2", tag = "definition-archetype",
        params(
            ("offset" = Option<u64>, Query,
             description = "0-based offset into the id list.",
             example = 0),
            ("fetch" = Option<u64>, Query,
             description = "Number of ids to return from `offset` \
                            (absent or `0` = all).",
             example = 20)
        ),
        responses(
            (status = 200, description = "Every stored AOM2 artefact HRID, \
                                          ascending; `[]` on an empty store.",
             body = Vec<String>,
             example = json!(["openEHR-EHR-COMPOSITION.cnf_minimal.v1.0.0"])),
            (status = 400, description = "`offset`/`fetch` is not a non-negative \
                                          integer.", body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 406, description = "An id list is served as \
                                          `application/json` only.",
             body = serde_json::Value)
        )
    )]
    definition_artefact_adl2_list => artefact_adl2_list
}

guarded_handler! {
    /// Count every stored ADL 2 artefact (`GET /definition/artefact/adl2/count`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). The body
    /// is a bare JSON number, as for the archetype count.
    #[utoipa::path(
        get, path = "/definition/artefact/adl2/count", tag = "definition-archetype",
        responses(
            (status = 200, description = "The total number of stored AOM2 \
                                          artefacts, as a bare JSON number.",
             body = i64, example = json!(0)),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 406, description = "The count is served as \
                                          `application/json` only.",
             body = serde_json::Value)
        )
    )]
    definition_artefact_adl2_count => artefact_adl2_count
}

guarded_handler! {
    /// Delete one stored ADL 2 artefact
    /// (`DELETE /definition/artefact/adl2/{artefact_id}`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs). It deletes over the whole AOM2
    /// artefact union — archetype, template or OPT. The released ADL 2 group has no
    /// DELETE at all.
    #[utoipa::path(
        delete, path = "/definition/artefact/adl2/{artefact_id}", tag = "definition-archetype",
        params(
            ("artefact_id" = String, Path,
             description = "The AOM2 artefact HRID (case-insensitive, per BASE \
                            `master05` §\"Composite Identifiers and Case\").",
             example = "openEHR-EHR-COMPOSITION.cnf_minimal.v1.0.0")
        ),
        responses(
            (status = 204, description = "Removed. No body — the definition store \
                                          keeps no version history for AOM2 \
                                          artefacts."),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).", body = serde_json::Value),
            (status = 403, description = "The authenticated principal carries the \
                                          configured read-only role: this route \
                                          writes the definition store, so it is \
                                          refused before the store is touched.",
             body = serde_json::Value),
            (status = 404, description = "No artefact with that id. This is also \
                                          the answer for a syntactically malformed \
                                          HRID: the store key is opaque and \
                                          case-insensitively matched, so an \
                                          unparseable id is simply an id nothing \
                                          is stored under.",
             body = serde_json::Value),
            (status = 409, description = "The artefact is a template kind that \
                                          compositions still reference (the count \
                                          is named in the body): deleting it would \
                                          orphan committed content, so the store \
                                          refuses. Archived content counts too. \
                                          Also when another stored artefact does \
                                          not compile without it (a slot filler, \
                                          `use_archetype` or specialisation \
                                          parent, directly or through another): \
                                          the body names every one.",
             body = serde_json::Value)
        )
    )]
    definition_artefact_adl2_delete => artefact_adl2_delete
}

// ── operations ────────────────────────────────────────────────────────────────

/// The `definition_archetype_adl14_list` operation.
pub(crate) async fn archetype_adl14_list(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let q = parts.query.as_deref();
    let ids = state.backend().list_archetypes_adl14(page(q)?).await?;
    Ok(negotiate::body::respond(h, StatusCode::OK, &ids))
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
    negotiate::decode::require_text_plain(h)?;
    let adl = negotiate::decode::text_body(&parts.body)?;
    let archetype_id = state.backend().upload_archetype(adl).await?;
    Ok(created(&state, h, "adl1.4", &archetype_id))
}

/// The `definition_archetype_adl2_upload` operation.
pub(crate) async fn archetype_adl2_upload(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    negotiate::decode::require_text_plain(h)?;
    let adl = negotiate::decode::text_body(&parts.body)?;
    let archetype_id = state.backend().archetype_adl2_upload(&adl).await?;
    Ok(created(&state, h, "adl2", &archetype_id))
}

/// The `definition_archetype_adl2_get` operation.
pub(crate) async fn archetype_adl2_get(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let archetype_id = path_segment(&parts, "archetype_id")?;
    let adl = state.backend().archetype_adl2_get(&archetype_id).await?;
    Ok(adl_text_response(adl))
}

/// The `201` of an archetype upload: the stored id as the body and its
/// address under the `release` segment (`adl1.4` or `adl2`) as `Location`.
fn created(state: &AppState, h: &http::HeaderMap, release: &str, archetype_id: &str) -> Response {
    let location = format!(
        "{}/definition/archetype/{release}/{}",
        state.config().api.extensions_path(),
        urlencoding::encode(archetype_id)
    );
    let mut resp = negotiate::body::respond(h, StatusCode::CREATED, &archetype_id);
    if let Ok(value) = HeaderValue::from_str(&location) {
        resp.headers_mut().insert(header::LOCATION, value);
    }
    resp
}

/// The `definition_archetype_adl14_get` operation.
pub(crate) async fn archetype_adl14_get(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let archetype_id = path_segment(&parts, "archetype_id")?;
    let adl = state.backend().get_archetype(&archetype_id).await?;
    Ok(adl_text_response(adl))
}

/// The `definition_archetype_adl14_delete` operation.
pub(crate) async fn archetype_adl14_delete(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let archetype_id = path_segment(&parts, "archetype_id")?;
    state.backend().delete_archetype(&archetype_id).await?;
    Ok(negotiate::body::empty(StatusCode::NO_CONTENT))
}

/// The `definition_archetype_adl2_list` operation.
pub(crate) async fn archetype_adl2_list(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let q = parts.query.as_deref();
    let ids = state.backend().list_archetypes_adl2(page(q)?).await?;
    Ok(negotiate::body::respond(h, StatusCode::OK, &ids))
}

/// The `definition_archetype_adl2_count` operation.
pub(crate) async fn archetype_adl2_count(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let count = state.backend().archetypes_count_adl2().await?;
    Ok(negotiate::body::respond(h, StatusCode::OK, &count))
}

/// The `definition_artefact_adl2_list` operation.
pub(crate) async fn artefact_adl2_list(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let q = parts.query.as_deref();
    let ids = state.backend().list_artefacts(page(q)?).await?;
    Ok(negotiate::body::respond(h, StatusCode::OK, &ids))
}

/// The `definition_artefact_adl2_count` operation.
pub(crate) async fn artefact_adl2_count(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let count = state.backend().artefacts_count().await?;
    Ok(negotiate::body::respond(h, StatusCode::OK, &count))
}

/// The `definition_artefact_adl2_delete` operation.
pub(crate) async fn artefact_adl2_delete(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let artefact_id = path_segment(&parts, "artefact_id")?;
    state.backend().delete_artefact(&artefact_id).await?;
    Ok(negotiate::body::empty(StatusCode::NO_CONTENT))
}

/// Render stored ADL source as `text/plain` — the media type the module's
/// [`ADL_TEXT`] note grounds.
fn adl_text_response(adl: String) -> Response {
    let mut resp = (StatusCode::OK, adl).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(ADL_TEXT));
    resp
}

/// Read the list cursor from the
/// `offset` / `fetch` query parameters.
///
/// # Errors
/// A `400` naming the parameter that is negative, no number, or given more
/// than once.
pub(crate) fn page(query: Option<&str>) -> Result<Page, RestError> {
    Ok(Page {
        item_offset: cursor_param(query, "offset")?,
        items_to_fetch: cursor_param(query, "fetch")?,
    })
}

/// One optional non-negative cursor parameter.
fn cursor_param(query: Option<&str>, key: &str) -> Result<Option<u64>, RestError> {
    match params::query_param(query, key)? {
        None => Ok(None),
        Some(raw) => match raw.parse::<u64>() {
            Ok(count) => Ok(Some(count)),
            Err(_not_a_count) => Err(not_a_count(key, &raw)),
        },
    }
}

/// The `400` of `given`, which is no `offset` or `fetch` a list can start from
/// or serve (ITS-REST `parameters/query/offset.yaml`: an `integer`, `0`-based).
pub(super) fn not_a_count(key: &str, given: &str) -> RestError {
    RestError::from(ApiError::BadRequest(format!(
        "query parameter `{key}` must be a non-negative integer, got {given:?}"
    )))
}

/// Read a required path segment (a missing segment is impossible for a matched
/// route, so it is a routing bug → `500`).
pub(super) fn path_segment(parts: &RequestParts, key: &str) -> Result<String, RestError> {
    parts.path.get(key).cloned().ok_or_else(|| {
        RestError::from(ApiError::Internal(format!(
            "missing path parameter `{key}`"
        )))
    })
}
