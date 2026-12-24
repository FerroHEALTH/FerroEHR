// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADMIN **dump/load** wire — **our own extension**.
//!
//! NOTE: no openEHR specification governs this wire: the export spec, its formats
//! and compressions, the fail report and the 1024 kb `segment_split_size` default
//! are FerroEHR's own design.
//!
//! No openEHR ITS-REST operation governs either route here. The released Admin
//! API is exactly two EHR deletes (`specifications/admin.openapi.yaml` →
//! `operations/admin_ehr_delete.yaml` + `operations/admin_ehr_delete_all.yaml`).
//! `POST /admin/dump` exports every EHR to a location on the server's file
//! system; `POST /admin/load` populates the repository from such an archive,
//! where an EHR whose id already exists fails for that EHR alone.
//!
//! These routes are **excluded from ITS-REST wire conformance**: they gate the
//! `EhrDumpLoad` CAPABILITY verdict only.
//!
//! The dump body is the export spec (`logical_format`, `compression_format`,
//! the mandatory `segment_split_size` in kb) plus the `file_sys_loc`
//! location; the format values are `openehr_canonical_xml` /
//! `openehr_canonical_json` and `zip` / `7z`.
//!
//! `encoding` is REFUSED with a `400`: no encoding is defined, so no text a
//! client could send names one.
//!
//! Both operations return a list of fail reports (`entity_type`, `entity_id`,
//! `dump_status`, `error [0..1]`), so both answer `200` with a JSON array —
//! empty when every entity succeeded. The array is the resource; there is no
//! envelope, because no spec defines one.
//!
//! Under `Accept: application/x-ndjson` both answer at once and stream their
//! progress, as the integrity sweep does (`super::integrity`), so the server's
//! request timeout never cuts them. The work runs on when the client leaves: a
//! load half done is worse than one nobody watches.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use std::time::Duration;

use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use openehr_its::rest::runtime::ApiError;

use ferroehr::error::{ErrorChain, ServiceError};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::dump_load::{ArchiveProgress, Loaded, PreparedExport, PreparedLoad};
use ferroehr::service::admin::types::{
    CompressionFormat, DumpLoadFailReport, ExportFormat, ExportSpec,
};
use ferroehr::system_log::access_context;
use ferroehr::system_log::event::AuditEvent;
use ferroehr::system_log::recorder::{self, WriteFacts, WriteRecorder};

use super::body::{AdminDisabled, NotAdminClass};
use crate::api::refusals::JsonBodyRequired;
use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::{RestError, detail_of};
use crate::state::AppState;
use crate::system_log::middleware::outcome_from_status;
use crate::system_log::written::learn_object;

/// The dump/load extension routes as a native `utoipa-axum` router — **no
/// ITS-REST contract** (see the module docs). Group-relative paths (nested
/// under the extensions root); every operation runs through [`guarded_dispatch`](crate::api::guarded_dispatch) onto
/// its handler.
pub(crate) fn dump_load_routes() -> OpenApiRouter<AppState> {
    // One `routes!` per PATH (handlers in a single call must share the path).
    OpenApiRouter::new()
        .routes(routes!(admin_dump))
        .routes(routes!(admin_load))
}

guarded_handler! {
    /// Export every EHR to a file-system archive (`POST /admin/dump`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs).
    #[utoipa::path(
        post, path = "/admin/dump", tag = "admin-dump-load",
        params(
            ("Accept" = Option<String>, Header,
             description = "`application/x-ndjson` streams the dump as it runs, \
                            which is how a large repository is taken in one pass: \
                            the aggregated form answers when the work is done and \
                            is bounded by the server's request timeout. The \
                            stream must be asked for by name: a wildcard, or no \
                            `Accept` at all, keeps the aggregated list. Our own \
                            extension; no openEHR spec governs this media type."),
        ),
        request_body(content = serde_json::Value,
                     description = "The export parameters as one object: \
                                    `file_sys_loc` (required, the archive location \
                                    on the SERVER's file system) plus the \
                                    export parameters `logical_format` \
                                    (`openehr_canonical_json`, the default, keeps \
                                    each version's payload inline as canonical \
                                    JSON \\| `openehr_canonical_xml` externalizes \
                                    it as a `versions/<version_uid>.xml` \
                                    `ORIGINAL_VERSION` document under the ITS-XML \
                                    published `<version>` root; the archive's own \
                                    manifest/segment envelope is JSON in both), \
                                    `compression_format` \
                                    (`zip` \\| `7z`; absent = uncompressed) and \
                                    `segment_split_size` (kb, default 1024). \
                                    The extension defines no `encoding`, so any \
                                    value is refused.",
                     example = json!({
                         "file_sys_loc": "/tmp/openehr-export",
                         "logical_format": "openehr_canonical_json",
                         "compression_format": "zip",
                         "segment_split_size": 1024
                     })),
        responses(
            (status = 200, description = "The archive was written. The body is the \
                                          list of fail reports the \
                                          operation returns — EMPTY when every EHR \
                                          was dumped successfully. The archive \
                                          gets the name a load looks for only when \
                                          it is complete, so a dump that was cut \
                                          off leaves none. \
                                          Under `Accept: application/x-ndjson` \
                                          the answer is one JSON object per line, \
                                          each with a `type`: `progress` every two \
                                          seconds, and one closing `summary`, \
                                          whose `reports` is that list. A run \
                                          that stops after the answer began ends \
                                          with an `error` line instead: read to \
                                          the end to tell a finished run from one \
                                          that stopped. The work runs on when the \
                                          client leaves.",
             content(
                 (Vec<serde_json::Value> = "application/json", example = json!([])),
                 (String = "application/x-ndjson", example = json!(
                     "{\"type\":\"progress\",\"ehrs\":1200,\"ehrs_total\":4096,\"parties\":0}\n\
                      {\"type\":\"summary\",\"ehrs\":4096,\"parties\":4100,\"reports\":[],\
                       \"elapsed_ms\":913000}\n"
                 )),
             )),
            (status = 400, description = "`file_sys_loc` is absent or blank, a \
                                          format value names no member of its \
                                          vendored enumeration, `encoding` is \
                                          present (the extension defines no \
                                          encoding), or `segment_split_size` is \
                                          not a positive integer.",
             body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal). Our own authorization design \
                                          — the released admin operations carry \
                                          `security: []`.",
             body = serde_json::Value),
            NotAdminClass,
            AdminDisabled,
            (status = 409, description = "The location holds an archive already, \
                                          or a dump into it still runs. It is left \
                                          as it is; name another location.",
             body = serde_json::Value),
            JsonBodyRequired,
            (status = 500, description = "The location, a \
                                          segment entry, a version-payload entry or \
                                          the manifest could not be created or \
                                          written.",
             body = serde_json::Value)
        )
    )]
    admin_dump => |state, parts| {
            super::body::gated(state, parts, dump)
        }
}

guarded_handler! {
    /// Populate the repository from a file-system archive (`POST /admin/load`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module
    /// docs).
    #[utoipa::path(
        post, path = "/admin/load", tag = "admin-dump-load",
        params(
            ("Accept" = Option<String>, Header,
             description = "`application/x-ndjson` streams the load as it runs, \
                            which is how a large repository is taken in one pass: \
                            the aggregated form answers when the work is done and \
                            is bounded by the server's request timeout. The \
                            stream must be asked for by name: a wildcard, or no \
                            `Accept` at all, keeps the aggregated list. Our own \
                            extension; no openEHR spec governs this media type."),
        ),
        request_body(content = serde_json::Value,
                     description = "`{ \"file_sys_loc\": … }` — the archive \
                                    location on the SERVER's file system. \
                                    The load takes this ONE parameter, so the container \
                                    (loose files, `archive.zip` or `archive.7z`) \
                                    is detected from what the location holds and \
                                    the payload form comes from the archive's own \
                                    manifest `format` member.",
                     example = json!({ "file_sys_loc": "/tmp/openehr-export" })),
        responses(
            (status = 200, description = "The archive was read. The body is the \
                                          list of fail reports the \
                                          operation returns: one entry per entity \
                                          that did NOT load — notably \"import EHRs \
                                          with duplicate EHR ids will fail\", which \
                                          is reported per EHR and skipped, never \
                                          fatal, and so is a record whose \
                                          externalized `versions/*.xml` payload \
                                          will not read. An entry whose \
                                          `dump_status` is `true` did load, and its \
                                          `error` names the parties the record \
                                          refers to and that neither the archive nor \
                                          the repository holds. EMPTY when the whole \
                                          archive loaded and names no such party. \
                                          Under `Accept: application/x-ndjson` \
                                          the answer is one JSON object per line, \
                                          each with a `type`: `progress` every two \
                                          seconds, and one closing `summary`, \
                                          whose `reports` is that list. A run \
                                          that stops after the answer began ends \
                                          with an `error` line instead: read to \
                                          the end to tell a finished run from one \
                                          that stopped. The work runs on when the \
                                          client leaves.",
             content(
                 (Vec<serde_json::Value> = "application/json", example = json!([{ "entity_type": "EHR",
                                "entity_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                                "dump_status": false,
                                "error": "an EHR with this id already exists" }])),
                 (String = "application/x-ndjson", example = json!(
                     "{\"type\":\"progress\",\"ehrs\":1200,\"ehrs_total\":4096,\"parties\":0}\n\
                      {\"type\":\"summary\",\"ehrs\":4096,\"parties\":4100,\"reports\":[],\
                       \"elapsed_ms\":913000}\n"
                 )),
             )),
            (status = 400, description = "`file_sys_loc` is absent or blank, the \
                                          archive carries externalized multimedia \
                                          this server has no store for, or the \
                                          archive is malformed (`archive-invalid`): \
                                          the container, the manifest, a segment or \
                                          a blob entry is absent, truncated or does \
                                          not parse as an export archive, or the \
                                          manifest names no known logical format. \
                                          With `Prefer: return=representation` the \
                                          `archive` member names the entry or the \
                                          declared format.",
             body = serde_json::Value),
            (status = 401, description = "Unauthenticated. Our own authorization \
                                          design.",
             body = serde_json::Value),
            (status = 403, description = "Authenticated but not in the Admin class. \
                                          Our own authorization design.",
             body = serde_json::Value),
            AdminDisabled,
            (status = 409, description = "A load of this archive still runs.",
             body = serde_json::Value),
            JsonBodyRequired,
            (status = 500, description = "The location holds no archive \
                                          container, or the server's filesystem \
                                          refused a read of it. A corrupt \
                                          per-version payload entry is NOT here: it \
                                          belongs to exactly one EHR, so it is a \
                                          per-entity `200` report.",
             body = serde_json::Value)
        )
    )]
    admin_load => |state, parts| {
            super::body::gated(state, parts, load)
        }
}

/// The `admin_dump` operation.
pub(crate) async fn dump(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let body = negotiate::decode::json_value(h, &parts.body)?;
    let file_sys_loc = file_sys_loc(&body)?;
    learn_object(&file_sys_loc);
    let spec = export_spec(&body)?;
    if negotiate::accepts_ndjson(h) {
        let prepared = FerroEhrService::prepare_export(&file_sys_loc, &spec)?;
        return Ok(stream(&state, Work::Dump(prepared), file_sys_loc));
    }
    let reports = state.backend().export_ehrs(file_sys_loc, spec).await?;
    Ok(negotiate::body::respond(
        h,
        StatusCode::OK,
        &fail_reports(&reports),
    ))
}

/// The `admin_load` operation.
pub(crate) async fn load(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let body = negotiate::decode::json_value(h, &parts.body)?;
    let file_sys_loc = file_sys_loc(&body)?;
    learn_object(&file_sys_loc);
    if negotiate::accepts_ndjson(h) {
        let prepared = FerroEhrService::prepare_load(&file_sys_loc)?;
        return Ok(stream(&state, Work::Load(prepared), file_sys_loc));
    }
    // The load commits many times. Under a recorder of their own the commits
    // build no operation record, so the one record has the outcome of the whole.
    let reports = recorder::with_recorder(
        WriteRecorder::default(),
        Box::pin(state.backend().load_ehrs(file_sys_loc)),
    )
    .await?;
    Ok(negotiate::body::respond(
        h,
        StatusCode::OK,
        &fail_reports(&reports),
    ))
}

/// The opened work of a streamed answer.
enum Work {
    Dump(PreparedExport),
    Load(PreparedLoad),
}

impl Work {
    /// The operation's name, for the log.
    const fn name(&self) -> &'static str {
        match self {
            Self::Dump(_) => "dump",
            Self::Load(_) => "load",
        }
    }

    /// Runs the work to its end, leaving its progress in `told`.
    async fn run(
        self,
        service: &FerroEhrService,
        told: &tokio::sync::watch::Sender<ArchiveProgress>,
    ) -> Result<Loaded, ServiceError> {
        let on_progress = |done| {
            told.send_replace(done);
        };
        match self {
            Self::Dump(prepared) => {
                let progress = service.run_export(prepared, &on_progress).await?;
                Ok(Loaded {
                    progress,
                    reports: Vec::new(),
                })
            }
            Self::Load(prepared) => service.run_load(prepared, &on_progress).await,
        }
    }
}

/// How often a streamed answer says how far the work is, which also keeps a
/// proxy from closing a connection that would otherwise be silent while one
/// large EHR is written.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// How many lines wait for a slow client before a progress line is dropped.
const STREAM_BUFFER: usize = 4;

/// Answers `work` as a line-delimited JSON stream: a `progress` line every
/// [`PROGRESS_EVERY`], and one closing `summary` or `error` line, by which a
/// client tells a finished run from one that stopped.
///
/// The work is a task of its own that carries the request's caller, origin and
/// declarations ([`access_context::carried`]), so its access records name them.
/// Neither a slow client nor one that left holds it up. It writes the
/// request's operation record, on the archive at `location`, when it ends and
/// before its last line, so the record has the outcome of the work.
fn stream(state: &AppState, work: Work, location: String) -> Response {
    let service = state.backend_handle();
    let records = recorder::current().map_or_default(|recorder| {
        recorder.records_for(&WriteFacts {
            object_id: Some(location),
            ..WriteFacts::default()
        })
    });
    let (lines, mut waiting) = tokio::sync::mpsc::channel::<Bytes>(STREAM_BUFFER);
    drop(tokio::spawn(access_context::carried(async move {
        let name = work.name();
        let started = std::time::Instant::now();
        let (told, seen) = tokio::sync::watch::channel(ArchiveProgress::default());
        let mut run = std::pin::pin!(work.run(&service, &told));
        let mut every = tokio::time::interval(PROGRESS_EVERY);
        let outcome = loop {
            tokio::select! {
                outcome = &mut run => break outcome,
                _ = every.tick() => {
                    let now = *seen.borrow();
                    // NOTE: tokio mpsc Sender::try_send, a line a slow or absent client has no
                    // room for is left out, since the next one says more.
                    if lines.try_send(line(&progress_line(now))).is_err() {
                        tracing::trace!(operation = name, "a progress line found no reader");
                    }
                }
            }
        };
        let (last, status) = match outcome {
            Ok(done) => {
                tracing::info!(
                    operation = name,
                    ehrs = done.progress.ehrs,
                    parties = done.progress.parties,
                    failed = done.reports.len(),
                    "the streamed archive operation finished"
                );
                (summary_line(&done, started.elapsed()), StatusCode::OK)
            }
            Err(error) => {
                tracing::error!(
                    operation = name,
                    error = %ErrorChain::new(&error),
                    "the streamed archive operation stopped before its end"
                );
                let refusal = RestError::from(error);
                (error_line(&refusal), refusal.status())
            }
        };
        let last = match record(&service, records, status).await {
            Ok(()) => last,
            Err(error) => {
                tracing::error!(
                    operation = name,
                    error = %ErrorChain::new(&error),
                    "the record of the streamed archive operation could not be written"
                );
                unrecorded_line()
            }
        };
        if lines.send(line(&last)).await.is_err() {
            tracing::info!(operation = name, "the client left before the last line");
        }
    })));
    let stream = futures::stream::poll_fn(move |cx| {
        waiting
            .poll_recv(cx)
            .map(|line| line.map(Ok::<Bytes, std::convert::Infallible>))
    });
    let mut response = axum::body::Body::from_stream(stream).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(negotiate::APPLICATION_NDJSON),
    );
    response
}

/// Writes `records`, the operation record of work that ended with `status`.
///
/// # Errors
/// [`ServiceError::Unrecorded`] when the audit trail does not take it.
async fn record(
    service: &FerroEhrService,
    mut records: Vec<AuditEvent>,
    status: StatusCode,
) -> Result<(), ServiceError> {
    for record in &mut records {
        record.outcome = outcome_from_status(status);
    }
    service.record_events(records).await
}

/// One line of the stream: `value` and its terminator.
fn line(value: &Value) -> Bytes {
    let mut line = value.to_string();
    line.push('\n');
    Bytes::from(line)
}

/// The line that says how far the work is.
fn progress_line(done: ArchiveProgress) -> Value {
    json!({
        "type": "progress",
        "ehrs": done.ehrs,
        "ehrs_total": done.ehrs_total,
        "parties": done.parties,
    })
}

/// The last line of a run that finished, with the fail reports the aggregated
/// answer holds.
fn summary_line(done: &Loaded, elapsed: Duration) -> Value {
    json!({
        "type": "summary",
        "ehrs": done.progress.ehrs,
        "parties": done.progress.parties,
        "reports": fail_reports(&done.reports),
        "elapsed_ms": u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
    })
}

/// The last line of a run that stopped: the status the aggregated answer would
/// have, and what a refusal of the caller's archive says. The cause of a fault
/// of the server stays in its log.
fn error_line(refusal: &RestError) -> Value {
    let status = refusal.status();
    let message = if status.is_client_error() {
        detail_of(refusal.error())
    } else {
        "the work stopped before its end; see the server log".to_owned()
    };
    json!({ "type": "error", "status": status.as_u16(), "message": message })
}

/// The last line of a run whose record could not be written: no answer reports
/// an act the audit trail does not hold.
fn unrecorded_line() -> Value {
    json!({
        "type": "error",
        "status": StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        "message": "the work ended, but the audit trail could not record it; see the server log",
    })
}

/// Read the mandatory `file_sys_loc` that both operations take. An absent or
/// blank location names no location at all, a `400` refused before any
/// storage or filesystem work.
fn file_sys_loc(body: &Value) -> Result<String, RestError> {
    let raw = body
        .get("file_sys_loc")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            RestError::from(ApiError::BadRequest(
                "request body must carry a non-empty `file_sys_loc` string, a location \
                 on the server's file system (FerroEHR's own dump/load extension)"
                    .to_owned(),
            ))
        })?;
    Ok(raw.to_owned())
}

/// The default `segment_split_size` in kb.
fn export_spec(body: &Value) -> Result<ExportSpec, RestError> {
    // No encoding is defined, so no value a client can send names one.
    if body.get("encoding").is_some() {
        return Err(RestError::from(ApiError::BadRequest(
            "`encoding` is not accepted: FerroEHR's own dump/load extension defines no \
             encoding, so no value names one"
                .to_owned(),
        )));
    }
    let logical_format = enum_member::<ExportFormat>(
        body,
        "logical_format",
        &one_of(ExportFormat::ALL.iter().map(|f| f.as_str())),
    )?;
    let compression_format = enum_member::<CompressionFormat>(
        body,
        "compression_format",
        &one_of(CompressionFormat::ALL.iter().map(|f| f.as_str())),
    )?;
    let segment_split_size = match body.get("segment_split_size") {
        // An omitted size takes 1024 kb, so "just dump it" needs no tuning knob.
        None | Some(Value::Null) => 1024,
        Some(value) => value.as_i64().ok_or_else(|| {
            RestError::from(ApiError::BadRequest(format!(
                "`segment_split_size` must be an integer size in kb, got {value}"
            )))
        })?,
    };
    #[expect(
        clippy::map_err_ignore,
        reason = "`TryFromIntError` says only \"out of range\", which the 400 body \
                  already states while echoing the rejected size"
    )]
    let segment_split_size = i32::try_from(segment_split_size).map_err(|_| {
        RestError::from(ApiError::BadRequest(format!(
            "`segment_split_size` {segment_split_size} is outside the representable kb range"
        )))
    })?;
    Ok(ExportSpec {
        logical_format,
        compression_format,
        segment_split_size,
    })
}

/// Read one optional enumeration member from `field`. A present value that
/// names no member is a `400` (`precondition_violation`) — never silently
/// dropped, which would export in a format the caller did not ask for.
fn enum_member<T: std::str::FromStr<Err = ()>>(
    body: &Value,
    field: &str,
    accepted: &str,
) -> Result<Option<T>, RestError> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let raw = value.as_str().ok_or_else(|| {
                RestError::from(ApiError::BadRequest(format!(
                    "`{field}` must be a string, one of {accepted}, got {value}"
                )))
            })?;
            raw.parse::<T>().map(Some).map_err(|()| {
                RestError::from(ApiError::BadRequest(format!(
                    "`{field}` names no accepted value: {raw:?} (expected one of {accepted})"
                )))
            })
        }
    }
}

/// The accepted values of one export parameter, comma-separated for a
/// refusal's text.
fn one_of(names: impl Iterator<Item = &'static str>) -> String {
    names.collect::<Vec<_>>().join(", ")
}

/// Render the fail reports (`entity_type` 1..1, `entity_id` 1..1,
/// `dump_status` 1..1, `error` 0..1) as the response array. `error` is omitted
/// when the report carries none, matching its `[0..1]` multiplicity.
fn fail_reports(reports: &[DumpLoadFailReport]) -> Vec<Value> {
    reports
        .iter()
        .map(|r| {
            let mut entry = json!({
                "entity_type": r.entity_type,
                "entity_id": r.entity_id,
                "dump_status": r.dump_status,
            });
            if let Some(error) = &r.error
                && let Some(map) = entry.as_object_mut()
            {
                map.insert("error".to_owned(), Value::String(error.clone()));
            }
            entry
        })
        .collect()
}
