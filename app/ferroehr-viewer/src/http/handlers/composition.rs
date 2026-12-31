// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition of a record, its versions and its content.
//!
//! `GET /patients/{ehr_id}/compositions/{uid}` draws a version, `.../versions` its revision history with the changes of
//! a version against the one before, and `.../document` answers its content
//! in one format as JSON. `POST .../image` answers one image of a version, which
//! the page asks for when the reader opens it, and `.../missing-images` those the
//! CDR stored the version without.
//!
//! The path holds the ids the CDR minted and nothing else. Every read is the
//! user's own request to the CDR (ITS-REST 1.1.0 EHR API), which writes it
//! to its access log; no clinical value reaches a log line here.

use axum::Json;
use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::composition::{Format, Held, StoredImage, VersionUid};
use crate::cdr::compositions::{Listed, Narrowing};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::http::handlers::record::header;
use crate::http::handlers::template::unread;
use crate::views::composition::{Branch, Shown, revisions};
use crate::views::compositions::Row;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/compositions/{uid}", show);
    route.get("/patients/{ehr_id}/compositions/{uid}/latest", latest);
    route.get("/patients/{ehr_id}/compositions/{uid}/versions", versions);
    route.get("/patients/{ehr_id}/compositions/{uid}/document", document);
    route.post("/patients/{ehr_id}/compositions/{uid}/image", image);
    route.get(
        "/patients/{ehr_id}/compositions/{uid}/missing-images",
        missing_images,
    );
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
    let left_out = match (&version, &history) {
        (Ok(newest), Ok(history)) => {
            left_out(&cdr, &credential, ehr_id, (&uid, newest), history).await
        }
        _ => Vec::new(),
    };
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
            leftOut => left_out,
            nearby => nearby,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The last version of each branch of a composition that its newest version,
/// `shown`, does not come from: a change made here that a version received
/// later lacks. Empty for an older version, which its page calls one, and for a
/// composition without a branch, which costs no read.
async fn left_out(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    (uid, shown): (&VersionUid, &Held),
    history: &RevisionHistory,
) -> Vec<Branch> {
    let known: Vec<VersionUid> = history
        .items
        .iter()
        .filter_map(|item| item.version_id.value().parse().ok())
        .collect();
    if known.last() != Some(uid) {
        return Vec::new();
    }
    // NOTE: RM 1.2.0 common, REVISION_HISTORY.items: in most-recent-last order.
    cdr.branches_left_out(credential, ehr_id, (uid, shown), known)
        .await
        .iter()
        .map(Branch::of)
        .collect()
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
) -> laravel::Result<Page> {
    let uid = version_uid(&uid)?;
    let (head, history, version) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.revision_history(&credential, ehr_id, uid.object()),
        cdr.composition_version(&credential, ehr_id, &uid),
    );
    let record = header(head)?;
    // NOTE: RM 1.2.0 common, ORIGINAL_VERSION.preceding_version_uid: the version before one that
    // was changed here can be of another system, so its id is read and never counted down.
    let before = version.as_ref().ok().and_then(|held| {
        let before = held.original.preceding_version_uid.as_ref()?;
        before.value().parse::<VersionUid>().ok()
    });
    let shown_version = shown(&uid, version)?;
    let previous = match before {
        Some(before) => {
            let read = cdr.composition_version(&credential, ehr_id, &before).await;
            Some(Part::of("preceding version", read, |version| {
                Shown::of(&before, &version)
            }))
        }
        None => None,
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

/// The image a reader opens.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opened {
    /// Its `DV_MULTIMEDIA.uri`.
    uri: String,
}

/// An image, or why the page has none.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    /// The image as a `data:` URL.
    src: Option<String>,
    /// Whether the CDR's object store has lost it.
    lost: bool,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

// NOTE: our own design, an image is clinical content, so its `Debug` leaves it out.
impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("src", &self.src.is_some())
            .field("lost", &self.lost)
            .field("failure", &self.failure)
            .finish()
    }
}

/// `POST /patients/{ehr_id}/compositions/{uid}/image`: one image of a version.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id.
pub async fn image(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
    Json(opened): Json<Opened>,
) -> laravel::Result<Json<Image>> {
    let uid = version_uid(&uid)?;
    let read = cdr
        .composition_image(&credential, ehr_id, &uid, &opened.uri)
        .await;
    let none = Image {
        src: None,
        lost: false,
        failure: None,
    };
    Ok(Json(match read {
        Ok(StoredImage::Drawn(src)) => Image {
            src: Some(src),
            ..none
        },
        Ok(StoredImage::Lost) => Image { lost: true, ..none },
        Ok(StoredImage::Unshown) => none,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "composition image", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Image {
                failure: Some(failure),
                ..none
            }
        }
    }))
}

/// `GET /patients/{ehr_id}/compositions/{uid}/missing-images`: the URIs of the images
/// the CDR stored a version without.
///
/// A read that fails tells of none, since the page still says it of an image the reader
/// opens.
///
/// # Errors
/// Fails with a `404` when `uid` is no version id.
pub async fn missing_images(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
) -> laravel::Result<Json<Vec<String>>> {
    let uid = version_uid(&uid)?;
    let read = cdr.missing_images(&credential, ehr_id, &uid).await;
    Ok(Json(read.unwrap_or_else(|error| {
        let failure = error.failure();
        tracing::warn!(read = "composition notices", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
        Vec::new()
    })))
}
