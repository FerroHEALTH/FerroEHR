// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition of a record, its versions and its content.
//!
//! `GET /patients/{ehr_id}/compositions/{uid}` draws a version,
//! `.../versions` its revision history with the changes of a version against
//! the one before, and `.../document` answers its content in one format as
//! JSON. `DELETE /patients/{ehr_id}/compositions/{uid}`
//! commits a deleted version after the version `uid` and opens it.
//!
//! The path holds the ids the CDR minted and nothing else. Every read is the
//! user's own request to the CDR (ITS-REST 1.1.0 EHR API), which writes it
//! to its access log; no clinical value reaches a log line here.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::AuditChangeType;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::composition::{Format, VersionUid};
use crate::cdr::compositions::{Listed, Narrowing};
use crate::cdr::query::Scope;
use crate::cdr::status::audit_details;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::http::handlers::record::header;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::composition::{Shown, quantity_units, revisions};
use crate::views::compositions::Row;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/compositions/{uid}", show);
    route.delete("/patients/{ehr_id}/compositions/{uid}", remove);
    route.get("/patients/{ehr_id}/compositions/{uid}/versions", versions);
    route.get("/patients/{ehr_id}/compositions/{uid}/document", document);
}

/// The compositions the page lists beside the one it draws.
const NEARBY: u16 = 12;

/// The version uid of a path, or a `404`.
pub(crate) fn version_uid(text: &str) -> laravel::Result<VersionUid> {
    match text.parse() {
        Ok(uid) => Ok(uid),
        Err(_) => laravel::abort!(404),
    }
}

/// The version a read answered as the page draws it; a `404` of the CDR is
/// the page's own.
fn shown(
    uid: &VersionUid,
    read: Result<OriginalVersion<Composition>, CdrError>,
) -> laravel::Result<Part<Shown>> {
    if let Err(CdrError::Status {
        status: StatusCode::NOT_FOUND,
        ..
    }) = &read
    {
        laravel::abort!(404);
    }
    Ok(Part::of("composition version", read, |version| {
        Shown::of(uid, &version)
    }))
}

/// The print symbol of each UCUM unit of the quantities in `versions`, by
/// code; a unit the CDR answers none for is left out.
async fn symbols(
    cdr: &Cdr,
    credential: &Credential,
    versions: impl IntoIterator<Item = &Part<Shown>>,
) -> BTreeMap<String, String> {
    let mut units = BTreeSet::new();
    for version in versions {
        let Part::Read { value } = version else {
            continue;
        };
        let Some(document) = &value.document else {
            continue;
        };
        match quantity_units(document) {
            Ok(found) => units.extend(found),
            // NOTE: our own design, a symbol only spells a unit, so the page then writes the codes.
            Err(error) => tracing::warn!(line = error.line(), "a composition's units did not read"),
        }
    }
    cdr.print_symbols(credential, units).await
}

/// `GET /patients/{ehr_id}/compositions/{uid}`: a version of a composition
/// beside the record's latest compositions.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id, or the CDR holds no such
/// EHR or version.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
) -> laravel::Result<Page> {
    let uid = version_uid(&uid)?;
    let (nearby_aql, nearby_parameters) = Narrowing::default().page(0, NEARBY);
    let (head, version, history, nearby) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.composition_version(&credential, ehr_id, &uid),
        cdr.revision_history(&credential, ehr_id, uid.object()),
        cdr.query(
            &credential,
            Scope::Record(ehr_id),
            &nearby_aql,
            &nearby_parameters
        ),
    );
    let record = header(head)?;
    let composition = shown(&uid, version)?;
    let revisions = Part::of("revision history", history, |history| revisions(&history));
    let nearby = Part::of("nearby compositions", nearby.and_then(Listed::of), |rows| {
        rows.into_iter().map(Row::from).collect::<Vec<_>>()
    });
    let units = symbols(&cdr, &credential, [&composition]).await;
    Ok(inertia::render(
        "Record/Composition",
        props! {
            units => units,
            ehrId => ehr_id,
            record => record,
            composition => composition,
            revisions => revisions,
            nearby => nearby,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// Why a composition is deleted, as its confirmation posts it.
#[laravel::input]
#[validate(anyone)]
pub struct DeleteInput {
    /// The deleted version's audit description.
    // NOTE: ITS-REST 1.1.0 overview, "openehr-audit-details": the reason travels as a quoted
    // header value, which ends at a double quote and carries visible ASCII as text.
    #[validate(
        required.message("reason"),
        max_length(500).message("reasonLength"),
        regex(r"\A[ !#-~]*\z").message("reasonText")
    )]
    reason: String,
}

impl std::fmt::Debug for DeleteInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteInput").finish_non_exhaustive()
    }
}

/// `DELETE /patients/{ehr_id}/compositions/{uid}`: deletes the composition
/// whose latest version is `uid` and opens the deleted version; the earlier
/// versions stay readable.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id. Fails validation with
/// `reason` for a reason no header carries, `version` when `uid` is no
/// longer the latest version, and `cdr` for any other refusal or failure of
/// the CDR.
pub async fn remove(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
    Valid(input): Valid<DeleteInput>,
) -> laravel::Result<Redirect> {
    let uid = version_uid(&uid)?;
    let Ok(audit) = audit_details(AuditChangeType::Deleted.code(), input.reason.trim()) else {
        invalid!(reason => "reasonText");
    };
    match cdr
        .delete_composition(&credential, ehr_id, &uid, &audit)
        .await
    {
        Ok(deleted) => Ok(
            Redirect::to(format!("/patients/{ehr_id}/compositions/{deleted}"))
                .with(NOTICE, "compositionDeleted"),
        ),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "delete a composition", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            // NOTE: ITS-REST 1.1.0 EHR API, composition_delete: a `409` answers a version id that
            // is not the latest one, and a `412` a failed `If-Match`.
            if matches!(
                error.refused(),
                Some(StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED)
            ) {
                invalid!(version => "stale");
            }
            invalid!(cdr => failure.to_string());
        }
    }
}

/// The version a revision page compares.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VersionQuery {
    /// The trunk number of the version; the path's own when absent.
    version: Option<u32>,
}

/// `GET /patients/{ehr_id}/compositions/{uid}/versions`: the revision
/// history, and a version with the one before it.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id, or the CDR holds no such
/// EHR or version.
pub async fn versions(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
    Query(query): Query<VersionQuery>,
) -> laravel::Result<Page> {
    let uid = version_uid(&uid)?;
    let picked = match query.version {
        Some(number) if number > 0 => uid.with_number(number),
        _ => uid.clone(),
    };
    let before = picked
        .number()
        .filter(|number| *number > 1)
        .map(|number| picked.with_number(number - 1));
    let (head, history, version, previous) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.revision_history(&credential, ehr_id, uid.object()),
        cdr.composition_version(&credential, ehr_id, &picked),
        async {
            match &before {
                Some(before) => Some(cdr.composition_version(&credential, ehr_id, before).await),
                None => None,
            }
        },
    );
    let record = header(head)?;
    let shown_version = shown(&picked, version)?;
    let previous = match (&before, previous) {
        (Some(before), Some(read)) => Some(Part::of("preceding version", read, |version| {
            Shown::of(before, &version)
        })),
        _ => None,
    };
    let revisions = Part::of("revision history", history, |history| revisions(&history));
    let units = symbols(
        &cdr,
        &credential,
        [&shown_version].into_iter().chain(&previous),
    )
    .await;
    Ok(inertia::render(
        "Record/Versions",
        props! {
            units => units,
            ehrId => ehr_id,
            uid => uid.to_string(),
            record => record,
            revisions => revisions,
            version => shown_version,
            previous => previous,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The format a document read asks for.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatQuery {
    /// The format.
    format: Format,
}

/// A composition's content in one format, or how its read failed.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    /// The content, when it read.
    text: Option<String>,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

/// `GET /patients/{ehr_id}/compositions/{uid}/document?format=…`: a
/// version's content in one format.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id.
pub async fn document(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
    Query(query): Query<FormatQuery>,
) -> laravel::Result<Json<Document>> {
    let uid = version_uid(&uid)?;
    Ok(Json(
        match cdr
            .composition_text(&credential, ehr_id, &uid, query.format)
            .await
        {
            Ok(text) => Document {
                text: Some(text),
                failure: None,
            },
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "composition document", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Document {
                    text: None,
                    failure: Some(failure),
                }
            }
        },
    ))
}
