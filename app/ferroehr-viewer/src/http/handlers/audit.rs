// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /audit`: the audit trail, the CDR's audit records of a range of days, read
//! through IHE ITI-81 (`GET {root}fhir/r4/AuditEvent`), a page at a time.
//!
//! The days, the filters and the page are numbers and codes in the query; no
//! patient is ever in it. Each patient a page names is read from the patient
//! list by its subject id and namespace, sent in that search's body, so the
//! page draws the name, date of birth, sex and masked subject id the list
//! answers and never the identifier the record holds. The CDR writes every read
//! to its access log. No openEHR specification governs the trail: our own design.

use std::collections::BTreeMap;

use axum::extract::Query;
use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::audit::{Action, AuditBundle, AuditEvent, AuditQuery, FHIR_JSON, PatientId};
use crate::cdr::patients::PatientQuery;
use crate::cdr::{Cdr, CdrError, Credential, FailureKind};
use crate::config::Site;
use crate::views::audit::{Filters, Listing, Row, Trail};
use crate::views::part::Part;
use crate::views::patients::{PAGE_SIZES, Person, Subject, last_of};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/audit", index);
    route.get("/audit/export", export);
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
    let filters = filters(query, &zone);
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

/// `GET /audit/export`: the records the trail's filters select, as the FHIR
/// R4 searchset Bundle the CDR answers, for any ATNA tool to read.
///
/// # Errors
/// A `403` when the CDR refuses the user the trail, and the CDR's own status,
/// or a `502` when it gave none, when the read fails otherwise.
pub async fn export(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Query(query): Query<TrailQuery>,
) -> laravel::Result<Response> {
    let zone = TimeZone::get(&site.time_zone).unwrap_or(TimeZone::UTC);
    let filters = filters(query, &zone);
    // NOTE: a day the site's zone cannot place is no search to send.
    let Ok(mut search) = search(&filters, &zone) else {
        laravel::abort!(StatusCode::BAD_REQUEST);
    };
    // NOTE: IHE ITI-81 §3.81.4.2, the CDR's Bundle is the download, its masking and access rules with it.
    search.offset = 0;
    // NOTE: the CDR's ITI-81 search pages at most 1000 records; a longer trail carries its `next` link.
    search.count = 1000;
    let bundle = match cdr.audit_export(&credential, &search).await {
        Ok(bundle) => bundle,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "audit export", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            let status = match failure.kind {
                FailureKind::Forbidden => StatusCode::FORBIDDEN,
                _ => failure
                    .status
                    .and_then(|status| StatusCode::from_u16(status).ok())
                    .unwrap_or(StatusCode::BAD_GATEWAY),
            };
            laravel::abort!(status);
        }
    };
    let disposition = format!(
        "attachment; filename=\"audit-trail-{}-{}.json\"",
        filters.from, filters.to
    );
    Ok((
        [
            (http::header::CONTENT_TYPE, FHIR_JSON.to_owned()),
            (http::header::CONTENT_DISPOSITION, disposition),
        ],
        bundle,
    )
        .into_response())
}

/// What the query asks for, with the default of each missing or invalid
/// part: today in `zone`, one day, no filter, the first page of the first size.
fn filters(query: TrailQuery, zone: &TimeZone) -> Filters {
    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(zone.clone())
        .date();
    let from = query.from.unwrap_or(today);
    Filters {
        from,
        to: query.to.filter(|to| *to >= from).unwrap_or(from),
        failures: query.failures.unwrap_or(false),
        action: query.action,
        principal: query
            .principal
            .map(|principal| principal.trim().to_owned())
            .filter(|principal| !principal.is_empty()),
        page: query.page.unwrap_or(0),
        size: query
            .size
            .filter(|size| PAGE_SIZES.contains(size))
            .unwrap_or(PAGE_SIZES[0]),
    }
}

/// The ITI-81 search for the page `filters` choose, its days as instants of
/// `zone`.
fn search(filters: &Filters, zone: &TimeZone) -> Result<AuditQuery, CdrError> {
    let from = filters
        .from
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    let to = filters
        .to
        .saturating_add(1.day())
        .to_zoned_datetime(zone.clone())
        .map_err(|_bound| CdrError::Shape)?;
    Ok(AuditQuery {
        from: from.timestamp(),
        to: to.timestamp(),
        failures: filters.failures,
        action: filters.action,
        principal: filters.principal.clone(),
        offset: filters.page.saturating_mul(u32::from(filters.size)),
        count: filters.size,
    })
}

/// The page `filters` choose, with each patient it names read from the
/// patient list.
async fn page(
    cdr: &Cdr,
    credential: &Credential,
    filters: &Filters,
    zone: &TimeZone,
) -> Result<Listing, CdrError> {
    let query = search(filters, zone)?;
    let bundle = cdr.audit_events(credential, &query).await?;
    let people = people(cdr, credential, &bundle).await;
    let rows = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .map(|event| {
            let subject = event.patient().map_or(Subject::None, |subject| {
                people
                    .get(&key(&subject))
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

/// The key one patient has among those a page names.
fn key(patient: &PatientId) -> (Option<String>, String) {
    (patient.namespace.clone(), patient.value.expose().to_owned())
}

/// Each patient `bundle` names, by its namespace and subject id, as the
/// patient list answers it.
async fn people(
    cdr: &Cdr,
    credential: &Credential,
    bundle: &AuditBundle,
) -> BTreeMap<(Option<String>, String), Subject> {
    let patients: BTreeMap<_, _> = bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .filter_map(AuditEvent::patient)
        .map(|patient| (key(&patient), patient))
        .collect();
    let reads = patients
        .into_iter()
        .map(|(key, patient)| async move { (key, named(cdr, credential, &patient).await.0) });
    futures::future::join_all(reads).await.into_iter().collect()
}

/// The patient an audit record names and the EHR it holds for the patient,
/// read by the subject id and its namespace together: two namespaces may issue
/// one id, so an id whose EHR the list does not hold in that namespace, or
/// whose namespace the record does not say, names nobody.
pub(super) async fn named(
    cdr: &Cdr,
    credential: &Credential,
    patient: &PatientId,
) -> (Subject, Option<Uuid>) {
    let subject_last = last_of(patient.value.expose());
    if patient.namespace.is_none() {
        return (Subject::Unplaced { subject_last }, None);
    }
    let query = PatientQuery {
        subject_id: Some(patient.value.expose().to_owned()),
        subject_namespace: patient.namespace.clone(),
        limit: 1,
        ..PatientQuery::default()
    };
    match person(cdr, credential, &query).await {
        (Subject::Unlisted { .. }, _) => (Subject::Unlisted { subject_last }, None),
        found => found,
    }
}

/// The first patient the patient list answers `query` with, and the EHR it
/// holds for the patient.
pub(super) async fn person(
    cdr: &Cdr,
    credential: &Credential,
    query: &PatientQuery,
) -> (Subject, Option<Uuid>) {
    match cdr.patients(credential, query).await {
        Ok(list) => list.patients.into_iter().next().map_or(
            (Subject::Unlisted { subject_last: None }, None),
            |patient| {
                let ehr_id = patient.ehr_id;
                let person = Person::from(patient);
                (Subject::Known { person }, Some(ehr_id))
            },
        ),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "patient", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            (Subject::Unread, None)
        }
    }
}
