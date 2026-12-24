// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /access-log`: the access log across every record, a page at a time.
//!
//! `POST /access-log` is the same page once the CDR verified the log's chain.
//! `POST /access-log/checkpoint` signs a checkpoint of the log and
//! `POST /access-log/erase` replaces an entry by its tombstone; the CDR admits
//! both for its admin role alone.
//!
//! The days, the filters and the page are the query; no patient and no
//! accessor is ever in it, and an erasure names its entry in the body. Each
//! patient is read from the patient list by the EHR id, sent in that search's
//! body. The CDR writes every read of the log to the log itself. No openEHR
//! specification governs the review: our own design over the CDR's own
//! extension.

use std::collections::BTreeSet;

use axum::extract::{Query, RawQuery};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, ToSpan as _};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::access_review::{Provision, ReviewQuery};
use crate::cdr::patients::PatientQuery;
use crate::cdr::{Cdr, CdrError, Credential, FailureKind};
use crate::config::Site;
use crate::http::handlers::audit::person;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::access_log::Ground;
use crate::views::access_review::{Filters, Listing, Review, Row, Sealed, Verified, ehr_of};
use crate::views::part::Part;
use crate::views::patients::{PAGE_SIZES, Subject};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/access-log", index);
    route.post("/access-log", verify);
    route.post("/access-log/checkpoint", sign);
    route.post("/access-log/erase", erase);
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

/// `POST /access-log`: verifies the log's chain and draws the page with what
/// the verification found.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the review.
pub async fn verify(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<ReviewPageQuery>,
) -> laravel::Result<Page> {
    let verified = Part::of(
        "access log verification",
        cdr.verify_access_log(&credential).await,
        Verified::from,
    );
    let review = Review {
        verified: Some(verified),
        ..review(&cdr, &site, &credential, &query).await?
    };
    Ok(inertia::render(
        "Access/Review",
        props! { review => review },
    ))
}

/// The review as `query` drew it, with `notice`.
fn done(query: Option<String>, notice: &'static str) -> Redirect {
    let review = query.map_or_else(
        || String::from("/access-log"),
        |query| format!("/access-log?{query}"),
    );
    Redirect::to(review).with(NOTICE, notice)
}

/// `POST /access-log/checkpoint`: signs a checkpoint of the head of the log
/// and draws the review again.
///
/// # Errors
/// Fails validation with `checkpoint`, the failure's code, when the CDR
/// refuses or fails it.
pub async fn sign(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    RawQuery(query): RawQuery,
) -> laravel::Result<Redirect> {
    if let Err(error) = cdr.sign_access_log_checkpoint(&credential).await {
        let failure = error.failure();
        tracing::warn!(write = "sign an access log checkpoint", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
        invalid!(checkpoint => failure.to_string());
    }
    Ok(done(query, "checkpointSigned"))
}

/// The most characters a law, a provision or its words hold.
const MOST_CHARACTERS: usize = 500;

/// An erasure as its dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct EraseInput {
    /// The entry erased.
    #[validate(required.message("uid"))]
    uid: Option<String>,
    /// The law that orders the erasure.
    #[validate(required.message("law"))]
    law: Option<String>,
    /// The provision's code within the law.
    #[validate(required.message("provision"))]
    provision: Option<String>,
    /// The provision in words.
    #[validate(required.message("words"))]
    words: Option<String>,
}

impl std::fmt::Debug for EraseInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EraseInput").finish_non_exhaustive()
    }
}

/// `text` trimmed, when it is not empty and at most [`MOST_CHARACTERS`] long.
fn written(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty() && text.chars().count() <= MOST_CHARACTERS)
}

/// `text` as [`written`], when no blank stands in it, as in no code.
fn code(text: Option<String>) -> Option<String> {
    written(text).filter(|text| !text.contains(char::is_whitespace))
}

/// `POST /access-log/erase`: replaces an entry by its tombstone, on the
/// provision of a law that orders it, and draws the review again.
///
/// # Errors
/// Fails validation with `uid`, `law`, `provision` or `words` for a field
/// that is empty or longer than 500 characters, or a law or provision with a
/// blank in it, and with `cdr` when the CDR refuses or fails the erasure.
pub async fn erase(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    RawQuery(query): RawQuery,
    Valid(input): Valid<EraseInput>,
) -> laravel::Result<Redirect> {
    let Some(uid) = code(input.uid) else {
        invalid!(uid => "uid");
    };
    let Some(law) = code(input.law) else {
        invalid!(law => "law");
    };
    let Some(provision) = code(input.provision) else {
        invalid!(provision => "provision");
    };
    let Some(words) = written(input.words) else {
        invalid!(words => "words");
    };
    let provision = Provision {
        law,
        code: provision,
        words,
    };
    if let Err(error) = cdr
        .erase_access_log_entry(&credential, &uid, &provision)
        .await
    {
        let failure = error.failure();
        tracing::warn!(write = "erase an access log entry", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
        invalid!(cdr => failure.to_string());
    }
    Ok(done(query, "entryErased"))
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
    let (read, checkpoint) = futures::join!(
        page(cdr, credential, &filters, &zone),
        cdr.access_log_checkpoint(credential),
    );
    // NOTE: the review is the CDR's admin role's; a refusal of it is the no-access page.
    if read
        .as_ref()
        .is_err_and(|error| error.failure().kind == FailureKind::Forbidden)
    {
        laravel::abort!(403);
    }
    Ok(Review {
        filters,
        listing: Part::of("access log review", read, |listing| listing),
        checkpoint: Part::of("access log checkpoint", checkpoint, |newest| {
            newest.map(Sealed::from)
        }),
        verified: None,
    })
}

/// The page `filters` choose, with the patient of each record read from the
/// patient list.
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
    let people = futures::future::join_all(ehrs.into_iter().map(|ehr_id| async move {
        let query = PatientQuery {
            ehr_id: Some(ehr_id),
            limit: 1,
            ..PatientQuery::default()
        };
        (ehr_id, person(cdr, credential, &query).await.0)
    }))
    .await;
    let rows = review
        .entries
        .iter()
        .map(|record| {
            let subject = ehr_of(record)
                .and_then(|ehr_id| people.iter().find(|(read, _)| *read == ehr_id))
                .map_or(Subject::None, |(_, subject)| subject.clone());
            Row::of(record, subject)
        })
        .collect();
    Ok(Listing {
        rows,
        total: review.total,
        emergency: review.counts.emergency,
        refused: review.counts.refused,
    })
}
