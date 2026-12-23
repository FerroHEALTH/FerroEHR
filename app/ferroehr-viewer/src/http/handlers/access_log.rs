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
use crate::http::handlers::record::header;
use crate::views::access_log::{Listed, Record, Window};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/access-log", index);
    route.get("/patients/{ehr_id}/access-log/export", export);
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
        cdr.record(&credential, ehr_id),
        cdr.access_log_page(&credential, ehr_id, &from, 0),
    );
    let record = header(head)?;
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

/// `GET /patients/{ehr_id}/access-log/export`: the whole log as a file, each
/// record as the CDR answers it to this user, for the person who asks who
/// read their data (Regulation (EU) 2025/327, Art. 9).
///
/// # Errors
/// A `403` when the CDR refuses the user the log, and the CDR's own status,
/// or a `502` when it gave none, when the read fails otherwise.
pub async fn export(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Response> {
    let now = jiff::Timestamp::now();
    let whole = match cdr
        .access_log_whole(&credential, ehr_id, &now.to_string())
        .await
    {
        Ok(whole) => whole,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "access log export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            laravel::abort!(failure.answered());
        }
    };
    let disposition = format!(
        "attachment; filename=\"access-log-{}.json\"",
        now.strftime("%Y-%m-%d")
    );
    Ok((
        [(http::header::CONTENT_DISPOSITION, disposition)],
        Json(whole),
    )
        .into_response())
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
        cdr.record(&credential, ehr_id),
        cdr.access_log_record(&credential, ehr_id, &uid),
    );
    let record = header(head)?;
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
