// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log: `GET /patients/{ehr_id}/access-log` lists the
//! records of a period, newest first, and
//! `GET /patients/{ehr_id}/access-log/{uid}` draws one.
//!
//! The addresses hold the ids the CDR minted, the period and the place in it
//! and nothing else; the page narrows what it lists in the browser, so no
//! accessor's name reaches an address. The CDR records each of these reads
//! in the log it reads. No openEHR
//! specification governs the page: our own design over the draft access log
//! package's `ACCESS_LOG_ENTRY`, which the CDR answers to AQL.

use std::collections::BTreeSet;

use axum::extract::{Path, Query};
use http::StatusCode;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::access_log::{PAGE_ROWS, Span};
use crate::cdr::{Cdr, Credential, Failure, FailureKind};
use crate::config::Site;
use crate::http::handlers::access::named;
use crate::http::handlers::record::header_beside;
use crate::views::access_log::{Listed, Record, Who, Window};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/access-log", index);
    route.post("/access-log/export", export);
    route.get("/patients/{ehr_id}/access-log/{uid}", show);
}

/// The days back the page offers; the first is where it opens.
const PERIODS: [u16; 3] = [30, 90, 365];

/// The period and the place in it, as the address holds them.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogQuery {
    /// The days back, one of [`PERIODS`]; any other number opens the first.
    days: Option<u16>,
    /// Whether the period is everything the CDR holds.
    all: bool,
    /// The first day of a period of the reader's own.
    from: Option<Date>,
    /// Its last day.
    to: Option<Date>,
    /// How many newer records to pass over.
    offset: u64,
    /// The instant the period was first read at.
    at: Option<Timestamp>,
}

/// A period of the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Period {
    /// This many days back.
    Back(u16),
    /// Everything the CDR holds.
    Whole,
    /// From one day to another, both included.
    Days(Date, Date),
}

impl LogQuery {
    /// The period asked for: two days in either order, one day alone, all of
    /// it, or days back.
    fn period(&self) -> Period {
        match (self.from, self.to) {
            (Some(one), Some(other)) => Period::Days(one.min(other), one.max(other)),
            (Some(day), None) | (None, Some(day)) => Period::Days(day, day),
            (None, None) if self.all => Period::Whole,
            (None, None) => Period::Back(
                self.days
                    .filter(|days| PERIODS.contains(days))
                    .unwrap_or(PERIODS[0]),
            ),
        }
    }
}

impl Period {
    /// The instants of the period when it is read at `at`, its days in `zone`.
    ///
    /// NOTE: our own design, a day the time zone cannot place is an open end, so the page lists more
    /// than was asked for and never less.
    fn span(self, at: Timestamp, zone: &TimeZone) -> Span {
        let start = |day: Date| zone.to_timestamp(day.at(0, 0, 0, 0)).ok();
        let (from, to) = match self {
            Self::Back(days) => (
                at.checked_sub(SignedDuration::from_hours(24 * i64::from(days)))
                    .ok(),
                None,
            ),
            Self::Whole => (None, None),
            Self::Days(first, last) => (
                start(first),
                last.tomorrow()
                    .ok()
                    .and_then(start)
                    .and_then(|next| next.checked_sub(SignedDuration::from_micros(1)).ok()),
            ),
        };
        Span {
            from: from.map(|from| from.to_string()),
            to: to.map_or(at, |to| to.min(at)).to_string(),
        }
    }
}

/// Names each of `accessors` the log holds by reference, as far as the user may
/// read the parties; the log itself keeps the reference alone.
pub(super) async fn name_accessors(cdr: &Cdr, credential: &Credential, accessors: Vec<&mut Who>) {
    let ids: BTreeSet<String> = accessors
        .iter()
        .filter_map(|who| who.party().map(str::to_owned))
        .collect();
    if ids.is_empty() {
        return;
    }
    let (known, failure) = named(cdr.party_names(credential, &ids).await);
    for who in accessors {
        who.name_from(failure.is_none().then_some(&known));
    }
}

/// `GET /patients/{ehr_id}/access-log`: a part of the records of a period.
///
/// The period is the last thirty days unless the address says another. The
/// subject's own reads of their log are among the records, for the page to
/// show on request.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Query(query): Query<LogQuery>,
) -> laravel::Result<Page> {
    let now = Timestamp::now();
    let at = query.at.map_or(now, |at| at.min(now));
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let period = query.period();
    let span = period.span(at, &zone);
    let (head, page) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.access_log_page(&credential, ehr_id, &span, query.offset),
    );
    let record = header_beside(head, page.is_ok())?;
    let (days, from, to) = match period {
        Period::Back(days) => (Some(days), None, None),
        Period::Whole => (None, None, None),
        Period::Days(first, last) => (None, Some(first), Some(last)),
    };
    let mut log = Part::of("access log", page, |page| Window {
        days,
        from,
        to,
        offset: query.offset,
        at: at.to_string(),
        capped: page.len() >= usize::from(PAGE_ROWS),
        rows: page.iter().map(Listed::from).collect(),
    });
    if let Part::Read { value } = &mut log {
        let accessors = value.rows.iter_mut().filter_map(Listed::accessor_mut);
        name_accessors(&cdr, &credential, accessors.collect()).await;
    }
    Ok(inertia::render(
        "Record/AccessLog",
        props! {
            ehrId => ehr_id,
            record => record,
            log => log,
            now => now.to_string(),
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
    let whole = match cdr.access_log_whole(&credential, input.ehr_id).await {
        Ok(whole) => whole,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "access log export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            return (failure.answered(), Json(failure)).into_response();
        }
    };
    let disposition = format!(
        "attachment; filename=\"access-log-{}.json\"",
        Timestamp::now().strftime("%Y-%m-%d")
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
    let record = header_beside(head, matches!(read, Ok(Some(_))))?;
    let mut entry = match read.transpose() {
        Some(read) => Part::of("access log record", read, Record::from),
        None => Part::Failed {
            failure: Failure {
                kind: FailureKind::Refused,
                status: Some(StatusCode::NOT_FOUND.as_u16()),
            },
        },
    };
    if let Part::Read { value } = &mut entry {
        name_accessors(
            &cdr,
            &credential,
            value.accessor_mut().into_iter().collect(),
        )
        .await;
    }
    Ok(inertia::render(
        "Record/AccessLogEntry",
        props! {
            ehrId => ehr_id,
            record => record,
            entry => entry,
            now => Timestamp::now().to_string(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    use super::{LogQuery, Period};

    fn at() -> Timestamp {
        "2026-12-18T10:00:00Z".parse().expect("an instant")
    }

    fn asked(query: &LogQuery) -> (Option<String>, String) {
        let zone = TimeZone::get("Europe/Amsterdam").expect("a zone");
        let span = query.period().span(at(), &zone);
        (span.from, span.to)
    }

    #[test]
    fn a_period_ends_when_it_was_first_read() {
        let back = LogQuery {
            days: Some(90),
            ..LogQuery::default()
        };
        assert_eq!(
            asked(&back),
            (
                Some(String::from("2026-09-19T10:00:00Z")),
                String::from("2026-12-18T10:00:00Z")
            )
        );
        let whole = LogQuery {
            all: true,
            ..LogQuery::default()
        };
        assert_eq!(asked(&whole), (None, String::from("2026-12-18T10:00:00Z")));
    }

    #[test]
    fn days_of_your_own_are_whole_days_of_the_site_in_either_order() {
        let day = |text: &str| Some(text.parse().expect("a day"));
        let own = LogQuery {
            from: day("2026-12-02"),
            to: day("2026-12-01"),
            ..LogQuery::default()
        };
        assert_eq!(
            asked(&own),
            (
                Some(String::from("2026-11-30T23:00:00Z")),
                String::from("2026-12-02T22:59:59.999999Z")
            )
        );
    }

    #[test]
    fn another_number_of_days_opens_the_first_period() {
        let odd = LogQuery {
            days: Some(7),
            ..LogQuery::default()
        };
        assert_eq!(odd.period(), Period::Back(30));
    }
}
