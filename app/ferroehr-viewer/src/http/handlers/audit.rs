// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /audit`: the audit trail, the CDR's audit records of a range of days, read
//! through IHE ITI-81 (`GET {root}fhir/r4/AuditEvent`), a page at a time.
//!
//! The days, the filters and the page are numbers and codes in the query; no
//! patient is ever in it. Each patient a page names is read from the patient
//! list by its subject id, sent in that search's body, so the page draws the
//! name, date of birth, sex and masked subject id the list answers and never
//! the identifier the record holds. The CDR writes every read to its access
//! log. No openEHR specification governs the trail: our own design.

use std::collections::BTreeMap;

use axum::extract::Query;
use ferrohealth_secret::secret::Secret;
use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::cdr::audit::{Action, AuditBundle, AuditQuery};
use crate::cdr::patients::PatientQuery;
use crate::cdr::{Cdr, CdrError, Credential, FailureKind};
use crate::config::Site;
use crate::views::audit::{Filters, Listing, Person, Row, Subject, Trail};
use crate::views::part::Part;
use crate::views::patients::PAGE_SIZES;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/audit", index);
}

/// What a page of the trail asks for: a range of days, two filters and a
/// page.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrailQuery {
    /// The first day, `YYYY-MM-DD`; today in the site's time zone when absent.
    pub from: Option<Date>,
    /// The last day, included; the first day when absent or before it.
    pub to: Option<Date>,
    /// Only the records that did not succeed.
    pub failures: Option<bool>,
    /// Only the records of this action.
    pub action: Option<Action>,
    /// Only the records of this authenticated principal.
    pub principal: Option<String>,
    /// The zero-based page.
    pub page: Option<u32>,
    /// The page size, one of [`PAGE_SIZES`]; the first when absent or another.
    pub size: Option<u16>,
}

/// `GET /audit`: a page of the audit trail of a range of days.
///
/// # Errors
/// A `403`, the no-access page, when the CDR refuses the user the trail.
pub async fn index(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<TrailQuery>,
) -> laravel::Result<Page> {
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(zone.clone())
        .date();
    let from = query.from.unwrap_or(today);
    let page_size = query
        .size
        .filter(|size| PAGE_SIZES.contains(size))
        .unwrap_or(PAGE_SIZES[0]);
    let filters = Filters {
        from,
        to: query.to.filter(|to| *to >= from).unwrap_or(from),
        failures: query.failures.unwrap_or(false),
        action: query.action,
        principal: query
            .principal
            .map(|principal| principal.trim().to_owned())
            .filter(|principal| !principal.is_empty()),
        page: query.page.unwrap_or(0),
        size: page_size,
    };
    let read = page(&cdr, &credential, &filters, &zone).await;
    // NOTE: ITI-81 is the CDR's admin role's; a refusal of it is the no-access page.
    if read
        .as_ref()
        .is_err_and(|error| error.failure().kind == FailureKind::Forbidden)
    {
        laravel::abort!(403);
    }
    let trail = Trail {
        filters,
        listing: Part::of("audit", read, |listing| listing),
    };
    Ok(inertia::render("Audit/Trail", props! { trail => trail }))
}

/// The page `filters` choose, with each patient it names read from the
/// patient list.
async fn page(
    cdr: &Cdr,
    credential: &Credential,
    filters: &Filters,
    zone: &TimeZone,
) -> Result<Listing, CdrError> {
    let from = filters
        .from
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    let to = filters
        .to
        .saturating_add(1.day())
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    let query = AuditQuery {
        from: from.timestamp(),
        to: to.timestamp(),
        failures: filters.failures,
        action: filters.action,
        principal: filters.principal.clone(),
        offset: filters.page.saturating_mul(u32::from(filters.size)),
        count: filters.size,
    };
    let bundle = cdr.audit_events(credential, &query).await?;
    let people = people(cdr, credential, &bundle).await;
    let rows = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .map(|event| {
            let subject = event.patient().map_or(Subject::None, |subject| {
                people
                    .get(subject.expose())
                    .cloned()
                    .unwrap_or(Subject::Unread)
            });
            Row::of(event, subject)
        })
        .collect::<Vec<_>>();
    let shown = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    Ok(Listing {
        total: bundle.total.unwrap_or(shown),
        rows,
    })
}

/// Each patient `bundle` names, by its subject id, as the patient list
/// answers it.
async fn people(
    cdr: &Cdr,
    credential: &Credential,
    bundle: &AuditBundle,
) -> BTreeMap<String, Subject> {
    let subjects: BTreeMap<&str, &Secret> = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .filter_map(|event| event.patient())
        .map(|subject| (subject.expose(), subject))
        .collect();
    let reads = subjects.into_values().map(|subject| async move {
        let query = PatientQuery {
            subject_id: Some(subject.expose().to_owned()),
            limit: 1,
            ..PatientQuery::default()
        };
        let found = match cdr.patients(credential, &query).await {
            Ok(list) => list
                .patients
                .into_iter()
                .next()
                .map_or(Subject::Unlisted, |patient| Subject::Known {
                    person: Person::from(patient),
                }),
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "audit patient", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Subject::Unread
            }
        };
        (subject.expose().to_owned(), found)
    });
    futures::future::join_all(reads).await.into_iter().collect()
}
