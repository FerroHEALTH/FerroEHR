// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition of a record, its versions and its content.
//!
//! `GET /patients/{ehr_id}/compositions/{uid}` draws a version, `.../versions` its revision history with the changes of
//! a version against the one before, and `.../document` answers its content
//! in one format as JSON.
//!
//! The path holds the ids the CDR minted and nothing else. Every read is the
//! user's own request to the CDR (ITS-REST 1.1.0 EHR API), which writes it
//! to its access log; no clinical value reaches a log line here.

use axum::Json;
use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::composition::{Format, Held, VersionUid};
use crate::cdr::compositions::{Listed, Narrowing};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Failure};
use crate::http::handlers::record::header;
use crate::http::handlers::template::unread;
use crate::http::handlers::template::unread;
use crate::views::composition::{Shown, revisions};
use crate::views::compositions::Row;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/compositions/{uid}", show);
    route.get("/patients/{ehr_id}/compositions/{uid}/latest", latest);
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
fn shown(uid: &VersionUid, read: Result<Held, CdrError>) -> laravel::Result<Part<Shown>> {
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
    Ok(inertia::render(
        "Record/Composition",
        props! {
            ehrId => ehr_id,
            record => record,
            composition => composition,
            revisions => revisions,
            nearby => nearby,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// `GET /patients/{ehr_id}/compositions/{uid}/latest`: opens the newest version
/// of a composition known by its versioned object alone, as a legal mark names
/// one the record's lists leave out.
///
/// # Errors
/// Fails with a `404` when the CDR holds no such EHR or composition, a `403`
/// when the user may not read it, and a `502` for any other failure of the CDR.
pub async fn latest(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, object)): Path<(Uuid, Uuid)>,
) -> laravel::Result<Redirect> {
    let history = match cdr.revision_history(&credential, ehr_id, object).await {
        Ok(history) => history,
        Err(error) => match error.refused() {
            Some(StatusCode::NOT_FOUND) => laravel::abort!(404),
            Some(StatusCode::FORBIDDEN) => laravel::abort!(403),
            _ => return unread("versions of a composition", &error),
        },
    };
    // NOTE: RM 1.2.0 common, REVISION_HISTORY.items: in most-recent-last order.
    let Some(newest) = history.items.last() else {
        laravel::abort!(404);
    };
    let uid = version_uid(newest.version_id.value())?;
    Ok(Redirect::to(format!(
        "/patients/{ehr_id}/compositions/{uid}"
    )))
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
    Ok(inertia::render(
        "Record/Versions",
        props! {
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
