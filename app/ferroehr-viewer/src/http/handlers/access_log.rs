// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log: `GET /patients/{ehr_id}/access-log` lists the
//! records of the last thirty days, newest first, and
//! `GET /patients/{ehr_id}/access-log/{uid}` draws one.
//!
//! The paths hold the ids the CDR minted and nothing else; the page narrows
//! the window in the browser, so no accessor's name reaches an address. The
//! CDR records each of these reads in the log it reads. No openEHR
//! specification governs the page: our own design over the draft access log
//! package's ITS-REST resources.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::cdr::access_log::PAGE_ROWS;
use crate::http::handlers::record::header_beside;
use crate::views::access_log::{Listed, Record, Window};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/access-log", index);
    route.post("/access-log/export", export);
    route.get("/patients/{ehr_id}/access-log/{uid}", show);
}

/// The days the page reaches back.
const DAYS: u16 = 30;

/// `GET /patients/{ehr_id}/access-log`: the records of the last thirty days,
/// the subject's own reads of their log among them for the page to show on
/// request.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let from = jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_hours(24 * i64::from(DAYS)))
        .unwrap_or(jiff::Timestamp::MIN)
        .to_string();
    let (head, page) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.access_log_page(&credential, ehr_id, &from, 0),
    );
    let record = header_beside(head, page.is_ok())?;
    let log = Part::of("access log", page, |page| Window {
        days: DAYS,
        capped: page.entries.len() >= usize::from(PAGE_ROWS),
        rows: page.entries.iter().map(Listed::from).collect(),
    });
    Ok(inertia::render(
        "Record/AccessLog",
        props! {
            ehrId => ehr_id,
            record => record,
            log => log,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The log to export, as its page posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct ExportInput {
    /// The record whose log it is.
    ehr_id: Uuid,
}

impl std::fmt::Debug for ExportInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportInput").finish_non_exhaustive()
    }
}

/// `POST /access-log/export`: the whole log of a record as a file, each
/// entry as the CDR answers it to this user, for the person who asks who
/// read their data (Regulation (EU) 2025/327, Art. 9).
///
/// The record is named in the body, since a browser keeps the address of a
/// download in a list of its own. A failure is answered under the CDR's own
/// status for the page to draw.
pub async fn export(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<ExportInput>,
) -> Response {
    let now = jiff::Timestamp::now();
    let whole = match cdr
        .access_log_whole(&credential, input.ehr_id, &now.to_string())
        .await
    {
        Ok(whole) => whole,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "access log export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            return (failure.answered(), Json(failure)).into_response();
        }
    };
    let disposition = format!(
        "attachment; filename=\"access-log-{}.json\"",
        now.strftime("%Y-%m-%d")
    );
    (
        [(http::header::CONTENT_DISPOSITION, disposition)],
        Json(whole),
    )
        .into_response()
}

/// `GET /patients/{ehr_id}/access-log/{uid}`: one record of the log.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path((ehr_id, uid)): Path<(Uuid, String)>,
) -> laravel::Result<Page> {
    let (head, read) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.access_log_record(&credential, ehr_id, &uid),
    );
    let record = header_beside(head, read.is_ok())?;
    let entry = Part::of("access log record", read, Record::from);
    Ok(inertia::render(
        "Record/AccessLogEntry",
        props! {
            ehrId => ehr_id,
            record => record,
            entry => entry,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}
