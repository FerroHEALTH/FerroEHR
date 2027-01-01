// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /access-log`: the access log across every record, a page at a time.
//!
//! The days, the filters and the page are the query; no patient and no
//! accessor is ever in it. Each patient is read by the EHR id, sent in the body
//! of a query. The CDR writes every read of the log to the log itself. No
//! openEHR specification governs the review: our own design over AQL.

use std::collections::BTreeSet;

use axum::extract::Query;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, ToSpan as _};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::access_review::ReviewQuery;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::config::Site;
use crate::http::handlers::access_log::name_accessors;
use crate::http::handlers::audit::patients_of;
use crate::http::no_access::admitted;
use crate::views::access_log::Ground;
use crate::views::access_review::{Filters, Listing, Review, Row, ehr_of};
use crate::views::part::Part;
use crate::views::patients::{PAGE_SIZES, Subject};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-log", index);
}

/// The days before today the review reaches back when none are asked for.
const DAYS_BACK: i32 = 6;

/// What a page of the review asks for: a range of days, two filters and a
/// page.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReviewPageQuery {
    /// The first day, `YYYY-MM-DD`; the week that ends today when absent.
    pub from: Option<Date>,
    /// The last day, included; today when absent, the first day when before it.
    pub to: Option<Date>,
    /// Only the refused accesses.
    pub refused: Option<bool>,
    /// Only the accesses this ground admitted.
    pub ground: Option<Ground>,
    /// The zero-based page.
    pub page: Option<u32>,
    /// The page size, one of [`PAGE_SIZES`]; the first when absent or another.
    pub size: Option<u16>,
}

impl ReviewPageQuery {
    /// The filters the query chooses on the day `today`.
    fn filters(&self, today: Date) -> Filters {
        let from = self
            .from
            .unwrap_or_else(|| today.saturating_sub(DAYS_BACK.days()));
        Filters {
            from,
            to: self.to.unwrap_or(today).max(from),
            refused: self.refused.unwrap_or(false),
            ground: self.ground,
            page: self.page.unwrap_or(0),
            size: self
                .size
                .filter(|size| PAGE_SIZES.contains(size))
                .unwrap_or(PAGE_SIZES[0]),
        }
    }
}

/// `GET /access-log`: a page of the accesses to every record.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the review.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<ReviewPageQuery>,
) -> laravel::Result<Page> {
    let review = review(&cdr, &site, &credential, &query).await?;
    Ok(inertia::render(
        "Access/Review",
        props! { review => review },
    ))
}

/// The review `query` chooses.
///
/// # Errors
/// A `403` when the CDR refuses the user the review.
async fn review(
    cdr: &Cdr,
    site: &Site,
    credential: &Credential,
    query: &ReviewPageQuery,
) -> laravel::Result<Review> {
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(zone.clone())
        .date();
    let filters = query.filters(today);
    let read = page(cdr, credential, &filters, &zone).await;
    // NOTE: the review is the CDR's admin role's; a refusal of it is the no-access page.
    admitted(&read)?;
    Ok(Review {
        filters,
        listing: Part::of("access log review", read, |listing| listing),
    })
}

/// The page `filters` choose, with the patient of each record.
async fn page(
    cdr: &Cdr,
    credential: &Credential,
    filters: &Filters,
    zone: &TimeZone,
) -> Result<Listing, CdrError> {
    let start = |day: Date| {
        day.to_zoned_datetime(zone.clone())
            .map(|start| start.timestamp())
            .map_err(|_bound| CdrError::Shape)
    };
    let query = ReviewQuery {
        from: start(filters.from)?,
        to: start(filters.to.saturating_add(1.day()))?
            .checked_sub(SignedDuration::from_millis(1))
            .map_err(|_bound| CdrError::Shape)?,
        refused: filters.refused,
        ground: filters.ground,
        offset: filters.page.saturating_mul(u32::from(filters.size)),
        fetch: filters.size,
    };
    let review = cdr.access_log_review(credential, &query).await?;
    let ehrs: BTreeSet<Uuid> = review.entries.iter().filter_map(ehr_of).collect();
    let people = patients_of(cdr, credential, ehrs).await;
    let mut rows: Vec<Row> = review
        .entries
        .iter()
        .map(|record| {
            let subject = ehr_of(record)
                .and_then(|ehr_id| people.get(&ehr_id).cloned())
                .unwrap_or(Subject::None);
            Row::of(record, subject)
        })
        .collect();
    let accessors = rows.iter_mut().filter_map(|row| row.listed.accessor_mut());
    name_accessors(cdr, credential, accessors.collect()).await;
    Ok(Listing {
        rows,
        more: review.more,
    })
}
